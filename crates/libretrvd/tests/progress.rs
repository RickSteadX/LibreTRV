//! An admin's change of a class's progress and of a player's TRV mastery end to end: `xp.grant`
//! over the admin socket reaches a player in the hub as a kill's experience does, its level up with
//! it, and `level.set` of an account in no world is stored for its next entry; `mastery.set` in no
//! world is in the next entry's 0x1C4, and `mastery.grant` reaches the player at once on the
//! mastery's component; `boards.show` and `boards.clear` read and clear an experience board; a
//! `SetSubclass` is answered after the equip delay and a refusal at once. Every value is made up.

mod support;

use libretrv_admin::results::ClassProgressReport;
use libretrv_admin::{AccountId, AccountRef, LevelSetParams, Request, XpGrantParams};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_entity::{EntityView, UpdateView, Val, wires};
use libretrvd::world::net_event::Param;

use support::*;

const GLYPH: u64 = 900_000_000_000_961;
const EMAIL: &str = "zq.levels@example.invalid";

/// The active class's level and experience in a class progression 0x14.
fn active_progress(class: &libretrv_entity::ComponentView<'_>) -> (i64, i64) {
    let Some(Val::Int(active)) = class.get(0, 2) else {
        panic!("0x14 names no active class");
    };
    let at = |field: u64| match class.get(0, field) {
        Some(Val::List(values)) => match values.get(usize::try_from(active).unwrap()) {
            Some(Val::Int(value)) => *value,
            other => panic!("0x14 field {field}: {other:?}"),
        },
        other => panic!("0x14 field {field}: {other:?}"),
    };
    (at(0), at(1))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_experience_is_seen_at_once_and_a_level_set_at_the_next_entry() {
    let harness = Harness::start().await;
    let id = harness.allow_and_skip(GLYPH, "Zq Levels").await;
    let account = || AccountRef::Id(AccountId(id));
    let mut player = enter(&harness, GLYPH, EMAIL, 1).await;
    let mut admin = harness.admin().await;

    // 65 takes level 1 to 3 with 5 into it (20 and 40).
    let report: ClassProgressReport = admin
        .call_as(&Request::XpGrant(XpGrantParams {
            account: account(),
            amount: 65,
            class: None,
        }))
        .await
        .unwrap();
    assert!(report.online && report.active);
    assert_eq!(
        (report.after.level, report.after.xp, report.gained),
        (3, 5, 65)
    );
    // The own client: GrantExperience (65), ApplyLevelUpEffects (3, 0), then its class
    // progression at level 3.
    let mut events = Vec::new();
    let progression = loop {
        let message = player.world.next().await;
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let (actor, name, params) = server_event(&message);
            assert_eq!(actor, player.entity);
            events.push((name, params));
            continue;
        }
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID || events.len() < 2 {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        if let Some(class) = view.component(wires::CLASS) {
            break active_progress(class);
        }
    };
    assert_eq!(
        events,
        [
            ("GrantExperience".to_owned(), vec![Param::Int(65)]),
            (
                "ApplyLevelUpEffects".to_owned(),
                vec![Param::Int(3), Param::Uint(0)]
            ),
        ]
    );
    assert_eq!(progression, (3, 5));
    drop(player);
    harness.wait_for_sessions(0).await;

    // In no world: level 7 is stored, and the next entry's own entity holds it.
    let report: ClassProgressReport = admin
        .call_as(&Request::LevelSet(LevelSetParams {
            account: account(),
            level: 7,
            class: None,
        }))
        .await
        .unwrap();
    assert!(!report.online);
    assert_eq!((report.before.level, report.after.level), (3, 7));
    let again = enter(&harness, GLYPH, EMAIL, 2).await;
    let blob = again
        .loaded
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap()
        .to_vec();
    let entity = EntityView::parse(&blob).unwrap();
    let class = entity.component(wires::CLASS).unwrap();
    assert_eq!(active_progress(class), (7, 0));
    // Both were audited, naming the account.
    let rows: Vec<libretrv_admin::results::AuditEntry> = admin
        .call_as(&Request::AuditTail(libretrv_admin::AuditTailParams {
            n: 10,
            action_prefix: None,
        }))
        .await
        .unwrap();
    let actions: Vec<&str> = rows
        .iter()
        .filter(|row| row.target.as_deref() == Some(&format!("account:{id}")))
        .map(|row| row.action.as_str())
        .filter(|action| ["xp.grant", "level.set"].contains(action))
        .collect();
    assert_eq!(actions, ["xp.grant", "level.set"]);
}

const MASTERY_GLYPH: u64 = 900_000_000_000_962;
const MASTERY_EMAIL: &str = "zq.mastery@example.invalid";

/// The placeholder content with a made-up mastery track: levels 0 to 4 taking 0, 0, 25, 25 and
/// 50, level 2 naming reward 7 (key 200's power rank); every level up to 2 gives key 200's power
/// rank, 4, each above key 202's, 1.
fn mastery_content() -> std::sync::Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::{MasteryReward, MasteryTable, PowerRankTable, reward_kind};
    use std::collections::BTreeMap;

    let rank = |key| MasteryReward {
        kind: reward_kind::POWER_RANK,
        power_rank_key: key,
        ..MasteryReward::default()
    };
    let mut level_rewards = vec![Vec::new(); 5];
    level_rewards[2] = vec![7];
    let mastery = MasteryTable {
        deltas: vec![0, 0, 25, 25, 50],
        level_rewards,
        rewards: BTreeMap::from([(7, rank(200))]),
        recurring: vec![rank(200)],
        after_cap: vec![rank(202)],
        cap: 2,
        ..MasteryTable::default()
    };
    std::sync::Arc::new(
        std::sync::Arc::unwrap_or_clone(libretrvd::world::tables::placeholder())
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(200, 4), (202, 1)]),
            })
            .with_mastery(mastery),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_mastery_is_in_the_entry_and_a_grant_is_seen_at_once() {
    use libretrv_admin::results::MasteryReport;
    use libretrv_admin::{MasteryGrantParams, MasterySetParams};

    let harness = Harness::start_with(Options {
        world_content: Some(mastery_content()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(MASTERY_GLYPH, "Zq Mastery").await;
    let account = || AccountRef::Id(AccountId(id));
    let mut admin = harness.admin().await;
    // In no world: mastery 2, stored; its power rank 4 + 4 + 4 (reward 7).
    let report: MasteryReport = admin
        .call_as(&Request::MasterySet(MasterySetParams {
            account: account(),
            level: 2,
            track: Default::default(),
        }))
        .await
        .unwrap();
    assert!(!report.online);
    assert_eq!(
        (report.after.level, report.after.needed, report.power_rank),
        (2, Some(25), 12)
    );
    // The entry's own entity holds it: the rewards of levels 1 and 2, the level twice, no
    // experience into it, 25 in all.
    let mut player = enter(&harness, MASTERY_GLYPH, MASTERY_EMAIL, 1).await;
    let blob = player
        .loaded
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap()
        .to_vec();
    let entity = EntityView::parse(&blob).unwrap();
    let mastery = entity.component(0x1c4).unwrap();
    assert_eq!(mastery.get(0, 0), Some(Val::List(vec![Val::I64(7)])));
    assert_eq!(
        [1, 2, 3, 5].map(|field| mastery.get(0, field)),
        [
            Some(Val::Int(2)),
            Some(Val::Int(2)),
            Some(Val::Int(0)),
            Some(Val::Int(25))
        ]
    );
    // 100 more: 75 of it takes levels 3 and 4 (25 and 50); none is kept past the top.
    let report: MasteryReport = admin
        .call_as(&Request::MasteryGrant(MasteryGrantParams {
            account: account(),
            amount: 100,
            track: Default::default(),
        }))
        .await
        .unwrap();
    assert!(report.online);
    assert_eq!(
        (report.after.level, report.gained, report.power_rank),
        (4, 75, 14)
    );
    // The own client: GrantExperience and ApplyLevelUpEffects on the mastery's 226, then 0x1C4.
    let mut events = Vec::new();
    let shown = loop {
        let message = player.world.next().await;
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let constant = message.field(4).and_then(|field| field.value.as_int());
            let (_, name, params) = server_event(&message);
            events.push((name, params, constant));
            continue;
        }
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        if let Some(mastery) = view.component(0x1c4) {
            break mastery.get(0, 1);
        }
    };
    assert_eq!(shown, Some(Val::Int(4)));
    let [(grant, granted, at), (level_up, level, at_too)] = &events[..] else {
        panic!("{} events before the mastery", events.len());
    };
    assert_eq!(
        (grant.as_str(), level_up.as_str(), *at, *at_too),
        (
            "GrantExperience",
            "ApplyLevelUpEffects",
            Some(226),
            Some(226)
        )
    );
    assert_eq!(
        granted[..3],
        [Param::Int(75), Param::Int(-1), Param::Int(0)]
    );
    assert_eq!(granted.len(), 4);
    assert_eq!(level, &[Param::Int(4), Param::Uint(0)]);
    // A player who comes later sees its mastery level alone (the others' view of 0x1C4).
    harness
        .allow_and_skip(MASTERY_GLYPH + 1, "Zq Watcher")
        .await;
    let mut watcher = enter(&harness, MASTERY_GLYPH + 1, "zq.watcher@example.invalid", 2).await;
    let full = watcher
        .world
        .expect(wire::WorldPlayerFullData::TYPE_ID)
        .await;
    let blob =
        libretrvd::reading::read_zlib_unfinished(full.field(1).unwrap().value.as_bytes().unwrap())
            .unwrap();
    let seen = EntityView::parse_lenient(&blob).unwrap();
    let mastery = seen.component(0x1c4).unwrap();
    assert_eq!(mastery.get(0, 1), Some(Val::Int(4)));
    assert_eq!(mastery.get(0, 3), None, "owner only");
    drop(player);
}

const GEODE_GLYPH: u64 = 900_000_000_000_968;

/// The Geode track runs beside the TRV one: an admin's Geode grant is told on the Geode
/// mastery's 432 (its grant and level up), then 0x360, while 0x1C4 stays as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_geode_mastery_grant_is_told_on_432_and_0x360() {
    use libretrv_admin::results::MasteryReport;
    use libretrv_admin::{MasteryGrantParams, MasteryTrackName};

    let content = mastery_content();
    let track = content.mastery.clone();
    let content = std::sync::Arc::unwrap_or_clone(content)
        .with_geode_mastery(track, libretrv_content::tables::Multipliers::default());
    let harness = Harness::start_with(Options {
        world_content: Some(std::sync::Arc::new(content)),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GEODE_GLYPH, "Zq Geode").await;
    let mut player = enter(&harness, GEODE_GLYPH, "zq.geode@example.invalid", 1).await;
    let mut admin = harness.admin().await;
    let report: MasteryReport = admin
        .call_as(&Request::MasteryGrant(MasteryGrantParams {
            account: AccountRef::Id(AccountId(id)),
            amount: 30,
            track: MasteryTrackName::Geode,
        }))
        .await
        .unwrap();
    // Entered at 1, the official floor; level 2 takes 25 of the 30.
    assert_eq!((report.before.level, report.after.level), (1, 2));
    let mut told = Vec::new();
    let shown = loop {
        let message = player.world.next().await;
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let constant = message.field(4).and_then(|field| field.value.as_int());
            told.push((server_event(&message).1, constant));
            continue;
        }
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
            continue;
        }
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        assert!(view.component(0x1c4).is_none(), "the TRV track untouched");
        if let Some(geode) = view.component(0x360) {
            break [1, 3].map(|field| geode.get(0, field));
        }
    };
    assert_eq!(shown, [Some(Val::Int(2)), Some(Val::Int(5))]);
    let told: Vec<(&str, Option<i128>)> = told.iter().map(|(n, c)| (n.as_str(), *c)).collect();
    assert!(
        told.ends_with(&[
            ("GrantExperience", Some(432)),
            ("ApplyLevelUpEffects", Some(432))
        ]),
        "{told:?}"
    );
}

const FLOOR_GLYPH: u64 = 900_000_000_000_964;

/// The official authority raises a mastery of 0 to 1 at the world entry (FACT `FUN_1406f7120`): an
/// account that never gained any enters with level 1 in its own 0x1C4, no experience into it, and
/// level 1's power rank in its sheet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_at_mastery_0_enters_at_mastery_1() {
    let harness = Harness::start_with(Options {
        world_content: Some(mastery_content()),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(FLOOR_GLYPH, "Zq Floor").await;
    let player = enter(&harness, FLOOR_GLYPH, "zq.floor@example.invalid", 1).await;
    let blob = player
        .loaded
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap()
        .to_vec();
    let entity = EntityView::parse(&blob).unwrap();
    let mastery = entity.component(0x1c4).unwrap();
    assert_eq!(
        [1, 2, 3, 5].map(|field| mastery.get(0, field)),
        [
            Some(Val::Int(1)),
            Some(Val::Int(1)),
            Some(Val::Int(0)),
            Some(Val::Int(0))
        ]
    );
    // Level 1 gives key 200's power rank, 4, under the mastery's label.
    let stats = entity.component(0x0e).unwrap();
    let Some(Val::Map(modifiers)) = stats.get(0, 1) else {
        panic!("0x0E f1 {:?}", stats.get(0, 1));
    };
    let mastery = modifiers.iter().filter_map(|(_, modifier)| match modifier {
        Val::Obj(fields) if fields.get(0, 3) == Some(&Val::Str("metamods".into())) => {
            Some((fields.get(0, 0).cloned(), fields.get(0, 2).cloned()))
        }
        _ => None,
    });
    assert_eq!(
        mastery.collect::<Vec<_>>(),
        [(Some(Val::Int(25)), Some(Val::F32(4.0)))]
    );
}

const BOARDS_GLYPH: u64 = 900_000_000_000_963;
const BOARDS_EMAIL: &str = "zq.boards@example.invalid";

/// An admin's experience ranks this week, and a cleared board stays empty.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admins_experience_ranks_this_week_and_a_cleared_board_stays_empty() {
    use libretrv_admin::results::BoardReport;
    use libretrv_admin::{BoardsClearParams, BoardsShowParams};
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable};

    let board = |id, reset, tracking, source| Board {
        id,
        name: String::new(),
        reset,
        contest_only: false,
        tracking,
        source,
    };
    let mut content = std::sync::Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    content.leaderboards = LeaderboardTable {
        boards: [
            (21005, board(21005, 2, 1, BoardSource::XpAllClasses)),
            (1, board(1, 0, 0, BoardSource::MetaExperience)),
        ]
        .into(),
    };
    let harness = Harness::start_with(Options {
        world_content: Some(std::sync::Arc::new(content)),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(BOARDS_GLYPH, "Zq Boards").await;
    let account = || AccountRef::Id(AccountId(id));
    let _player = enter(&harness, BOARDS_GLYPH, BOARDS_EMAIL, 1).await;
    let mut admin = harness.admin().await;
    let show = || {
        Request::BoardsShow(BoardsShowParams {
            board: 21005,
            last: false,
        })
    };
    let scores = |report: &BoardReport| {
        let rows = report.rows.iter();
        rows.map(|row| (row.account.id, row.score))
            .collect::<Vec<_>>()
    };

    let _: ClassProgressReport = admin
        .call_as(&Request::XpGrant(XpGrantParams {
            account: account(),
            amount: 65,
            class: None,
        }))
        .await
        .unwrap();
    let _: ClassProgressReport = admin
        .call_as(&Request::LevelSet(LevelSetParams {
            account: account(),
            level: 7,
            class: None,
        }))
        .await
        .unwrap();
    let shown: BoardReport = admin.call_as(&show()).await.unwrap();
    assert_eq!(scores(&shown), [(AccountId(id), 65.0)]);

    let clear = |board| {
        Request::BoardsClear(BoardsClearParams {
            board,
            account: None,
        })
    };
    assert!(admin.call_as::<BoardReport>(&clear(1)).await.is_err());
    let cleared: BoardReport = admin.call_as(&clear(21005)).await.unwrap();
    assert_eq!((cleared.removed, scores(&cleared)), (Some(1), Vec::new()));
    let shown: BoardReport = admin.call_as(&show()).await.unwrap();
    assert_eq!(scores(&shown), []);
}

const SUBCLASS_GLYPH: u64 = 900_000_000_000_963;
const SUBCLASS_EMAIL: &str = "zq.subclass@example.invalid";

/// `SetSubclass (int class, int subclass, bool false)` on `actor`, the bool a uint 0, field 4 =
/// `constant` (10 as the real client sends it).
fn set_subclass(actor: u64, (class, subclass): (i64, i64), constant: u32) -> RawMessage {
    let params = [Param::Int(class), Param::Int(subclass), Param::Uint(0)];
    wire::WorldNetEvent {
        entity_id: actor,
        params: libretrv_codec::Blob::new(
            "NetEventParams",
            libretrvd::world::net_event::encode_params(&params),
        ),
        event_name: libretrvd::world::net_event::SET_SUBCLASS.to_owned(),
        event_constant: Some(constant),
        ..Default::default()
    }
    .to_raw()
}

/// Reads up to the next `OnSubclassChangeComplete` on `entity`, skipping the rest; its subclass.
async fn subclass_answer(conn: &mut Client, entity: u64) -> i64 {
    loop {
        let message = conn.next().await;
        if message.type_id != wire::WorldNetEvent::TYPE_ID {
            continue;
        }
        let (actor, name, params) = server_event(&message);
        if name == "OnSubclassChangeComplete" {
            assert_eq!(actor, entity);
            let [Param::Int(subclass)] = params[..] else {
                panic!("OnSubclassChangeComplete params {params:?}");
            };
            return subclass;
        }
    }
}

/// The Subclasses window's request over a game connection (docs/research/client-crashes.md
/// section 8): an accepted `SetSubclass` is answered no
/// sooner than `EQUIP_ANSWER_DELAY`, its reply then the own 0x14 naming it in f8; one in another
/// field 4 gets nothing, a refused one `-1` at once, and one sent while another waits `-1` before
/// the waiting one's answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subclass_request_is_answered_after_the_equip_delay_and_a_refusal_at_once() {
    let harness = Harness::start().await;
    let id = harness.allow_and_skip(SUBCLASS_GLYPH, "Zq Subclass").await;
    let mut admin = harness.admin().await;
    // Subclasses open at level 10 of some class; the adventurer (9) is the active class.
    let _: ClassProgressReport = admin
        .call_as(&Request::LevelSet(LevelSetParams {
            account: AccountRef::Id(AccountId(id)),
            level: 10,
            class: None,
        }))
        .await
        .unwrap();
    let mut player = enter(&harness, SUBCLASS_GLYPH, SUBCLASS_EMAIL, 1).await;
    let entity = player.entity;

    let asked = std::time::Instant::now();
    player.world.send(&set_subclass(entity, (9, 6), 10)).await;
    assert_eq!(subclass_answer(&mut player.world, entity).await, 6);
    assert!(asked.elapsed() >= libretrvd::world::EQUIP_ANSWER_DELAY);
    let own = player.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    let run = own.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let view = UpdateView::parse(&run).unwrap();
    let class = view.component(wires::CLASS).expect("the own 0x14");
    let Some(Val::List(subclasses)) = class.get(0, 8) else {
        panic!("0x14 f8 {:?}", class.get(0, 8));
    };
    assert_eq!((subclasses.len(), &subclasses[9]), (18, &Val::Int(6)));

    // Past the 0.5 s between changes: one in another field 4 is not a subclass request; a class
    // as its own subclass is refused at once; then one is taken and the next, sent while it
    // waits, is refused before its answer.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    player.world.send(&set_subclass(entity, (9, 1), 11)).await;
    player.world.send(&set_subclass(entity, (9, 9), 10)).await;
    assert_eq!(subclass_answer(&mut player.world, entity).await, -1);
    player.world.send(&set_subclass(entity, (9, 1), 10)).await;
    player.world.send(&set_subclass(entity, (9, 2), 10)).await;
    assert_eq!(subclass_answer(&mut player.world, entity).await, -1);
    assert_eq!(subclass_answer(&mut player.world, entity).await, 1);
}
