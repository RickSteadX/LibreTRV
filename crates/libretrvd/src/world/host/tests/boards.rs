//! Leaderboards.

use super::*;

/// A board ranks the kills, and a fifth request inside a second is throttled.
#[test]
fn board_ranks_kills_throttles_fifth() {
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable, player_metric};
    use libretrv_world::progress::{MAX_LEVEL, PARAGON_XP, ProgressChange};
    let board = |id, reset, tracking, metric| Board {
        id,
        name: String::new(),
        reset,
        contest_only: false,
        tracking,
        source: BoardSource::PlayerMetric { metric },
    };
    let paragon = player_metric("TotalPrestigeLevels").unwrap();
    let boards = [
        board(3, 0, 0, 1),
        board(21003, 2, 1, 1),
        board(21004, 2, 1, paragon),
    ];
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
    });
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let start = Instant::now();
    f.host.flush_due(&mut f.store, start);
    let mut batch = start;
    // Faes beside the player of `session`, all struck by its class ability.
    let mut kill = |f: &mut Fixture, session: u64, account, count| {
        f.step(session, [0.0; 3]);
        let spawned = f.host.spawn_objects(account, mob("fae"), count, ROLE);
        assert_eq!(spawned.unwrap().entities.len(), count);
        f.step(session, [2.5, 0.0, 0.0]);
        let strike = |f: &mut Fixture| {
            let session = SessionId(session);
            (f.host).strike(&mut f.store, session, Strike::Ability, None, batch)
        };
        assert!(
            (0..10).take_while(|_| strike(f) > 0).count() < 10,
            "faes alive"
        );
        batch += Duration::from_secs(1);
        f.host.think(&mut f.store, batch);
    };
    kill(&mut f, 1, alice, 3);
    kill(&mut f, 2, bob, 5);
    // Bob's kills written, Alice's still in her world only.
    f.host.leave(&mut f.store, SessionId(2));
    let now = start + Duration::from_secs(10);
    drain(&mut to_alice);
    let mut ask = |f: &mut Fixture, board, ask, request| {
        let asked = net_event::BoardRequest {
            board,
            ask,
            request,
        };
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        wire::WorldLeaderboardEntries::from_raw(answer).unwrap()
    };
    let zigzag = |id: AccountId| u8::try_from(id.0 * 2).unwrap();
    let mut records = vec![
        2,
        0,
        0,
        0,
        zigzag(bob),
        0,
        0,
        0,
        0,
        0,
        0,
        0x14,
        0x40,
        2,
        2,
        3,
    ];
    records.extend(b"Bob");
    records.extend([zigzag(alice), 0, 0, 0, 0, 0, 0, 0x08, 0x40, 4, 4, 5]);
    records.extend(b"Alice");
    for (board, request) in [(3, 300), (21003, 302)] {
        let answer = ask(&mut f, board, net_event::BoardAsk::Page(1, 10), request);
        let head = (answer.unknown_1, answer.unknown_3, answer.unknown_4);
        assert_eq!(head, (Some(request), Some(board), Some(2)));
        assert_eq!(answer.records.expose(), &records);
        let own = (
            answer.unknown_6.map(libretrv_codec::F64Bits::to_f64),
            answer.unknown_7,
        );
        assert_eq!((own, answer.unknown_8), ((Some(3.0), Some(2)), Some(2)));
        assert_eq!(answer.unknown_9, Some(protocol::BOARD_OK));
    }
    let params = [Param::Int64(-1), Param::Int(50), Param::Int64(301)];
    let params = net_event::parse_params(&net_event::encode_params(&params)).unwrap();
    let asked = net_event::board_request(net_event::GET_LEADERBOARD_RADIUS, &params).unwrap();
    let answer = ask(&mut f, asked.board, asked.ask, asked.request);
    let head = (answer.unknown_1, answer.unknown_3, answer.unknown_4);
    assert_eq!(head, (Some(301), Some(-1), Some(0)));
    assert_eq!(answer.records.expose(), &vec![0; 4]);
    assert_eq!((answer.unknown_7, answer.unknown_9), (Some(-1), Some(0)));
    let answer = ask(&mut f, 3, net_event::BoardAsk::Radius(50), 303);
    assert_eq!(answer.unknown_9, Some(protocol::BOARD_OK));
    let answer = ask(&mut f, 3, net_event::BoardAsk::Radius(50), 304);
    assert_eq!(answer.unknown_9, Some(protocol::BOARD_THROTTLED));

    // Carol's Paragon levels, gained before her join, are no gain of the week.
    let carol = f.account("Carol");
    let (_, _) = f.join(3, carol, 43);
    f.host.leave(&mut f.store, SessionId(3));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for change in [
        ProgressChange::SetLevel(MAX_LEVEL),
        ProgressChange::Gain(2 * PARAGON_XP),
    ] {
        let made = f
            .host
            .change_progress(&mut f.store, admin, "xp.grant", carol, None, change);
        made.unwrap();
    }
    let (mut to_carol, _) = f.join(4, carol, 44);
    drain(&mut to_carol);
    let asked = net_event::BoardRequest {
        board: 21004,
        ask: net_event::BoardAsk::Page(1, 10),
        request: 305,
    };
    f.host.board(&mut f.store, SessionId(4), asked, now);
    let answers = drain(&mut to_carol).into_iter();
    let answer = answers
        .filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID)
        .map(|m| wire::WorldLeaderboardEntries::from_raw(&m).unwrap());
    let heads = answer.map(|a| (a.unknown_4, a.unknown_7, a.unknown_9));
    let heads = heads.collect::<Vec<_>>();
    assert_eq!(heads, [(Some(0), Some(-1), Some(protocol::BOARD_OK))]);
}

/// Stored values rank, the tower times go lowest first, and a composite sums.
#[test]
fn values_rank_lowest_time_first() {
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable};
    use libretrv_world::tower::Difficulty;
    let board = |id, reset, source| Board {
        id,
        name: String::new(),
        reset,
        contest_only: false,
        tracking: 0,
        source,
    };
    let ranks = (0..18).map(|class| board(1000 + class, 0, BoardSource::PowerRankClass { class }));
    let mut boards: Vec<Board> = ranks.collect();
    boards.extend([
        board(1, 0, BoardSource::MetaExperience),
        board(
            -1,
            2,
            BoardSource::Tower {
                set: 0,
                difficulty: 0,
            },
        ),
        board(
            999,
            0,
            BoardSource::Composite {
                boards: (1000..1018).collect(),
                how: 0,
            },
        ),
    ]);
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
    });
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mastery = serde_json::json!({"level": 0, "xp": 0, "total": 1234});
    let kept = f
        .host
        .store_extra(&mut f.store, alice, progress::MASTERY_KEY, &mastery);
    kept.unwrap();
    let active = f.host.registry.stored_class(&mut f.store, alice).unwrap();
    let active = f.host.classes.wire(active).unwrap();
    let others = [(active + 1) % 18, (active + 2) % 18];
    let stored = others.into_iter().zip([300.0, 500.0]);
    let stored = stored.map(|(class, score)| libretrv_store::Score {
        board: 1000 + class,
        period_ends: 0,
        score,
        at: 1,
    });
    f.store
        .metrics()
        .upsert(&[], &[(alice, stored.collect())])
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let now = Instant::now();
    let mut ask = |f: &mut Fixture, board, request| {
        drain(&mut to_alice);
        let ask = net_event::BoardAsk::Page(1, 10);
        let asked = net_event::BoardRequest {
            board,
            ask,
            request,
        };
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        let answer = wire::WorldLeaderboardEntries::from_raw(answer).unwrap();
        let own = answer.unknown_6.map(libretrv_codec::F64Bits::to_f64);
        (
            answer.unknown_4,
            own,
            answer.unknown_7,
            answer.records.expose().clone(),
        )
    };
    let row = |id: AccountId, score: f64, at: u8, name: &str| {
        let mut row = vec![u8::try_from(id.0 * 2).unwrap()];
        row.extend(score.to_le_bytes());
        row.extend([at * 2, at * 2, u8::try_from(name.len()).unwrap()]);
        row.extend(name.as_bytes());
        row
    };
    let records = |rows: &[Vec<u8>]| {
        let mut records = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
        rows.iter().for_each(|row| records.extend(row));
        records
    };
    let mastery = records(&[row(alice, 1234.0, 1, "Alice")]);
    assert_eq!(
        ask(&mut f, 1, 400),
        (Some(1), Some(1234.0), Some(1), mastery)
    );

    let cleared = [(1, 95.0), (2, 80.0), (1, 100.0)].map(|(n, seconds)| Outgoing {
        to: SessionId(n),
        event: WorldEvent::FloorCleared {
            floor: 1,
            difficulty: Difficulty::Normal,
            seconds: Some(seconds),
            flawless: false,
        },
    });
    f.host
        .route_engine(&mut f.store, cleared.to_vec(), Instant::now());
    let times = records(&[row(bob, 80.0, 1, "Bob"), row(alice, 95.0, 2, "Alice")]);
    assert_eq!(ask(&mut f, -1, 401), (Some(2), Some(95.0), Some(2), times));

    let live = f.host.registry.power_rank(SessionId(1)).unwrap() as f64;
    let (size, own, at, _) = ask(&mut f, 999, 402);
    // Bob is listed at his live rank alone.
    assert_eq!((size, own, at), (Some(2), Some(800.0 + live), Some(1)));
}

/// The world boss, flawless Ultra, delve and five-star acts move their counters, a delve badge
/// pays from them, and Geode mastery ranks on its board and in the total mastery's.
#[test]
fn new_feeds_count_acts() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use libretrv_content::tables::{
        BadgeGroup, BadgeTable, BadgeTier, Board, BoardSource, Claim, Claims, Goal,
        LeaderboardTable,
    };
    use libretrv_world::tower::Difficulty;
    use libretrv_world::{Act, DelveKind};
    let board = |id, source| Board {
        id,
        name: String::new(),
        reset: 0,
        contest_only: false,
        tracking: 0,
        source,
    };
    let total = BoardSource::Composite {
        boards: vec![1, 20],
        how: 0,
    };
    let boards = [
        board(1, BoardSource::MetaExperience),
        board(20, BoardSource::GeodeMetaExperience),
        board(100, total),
    ];
    // delve_badge's first tier as two public delves (the install's asks 9).
    let tier = BadgeTier {
        rank: 0,
        rewards: vec!["delve_bronze".into()],
        class: "metric".into(),
        goal: Goal::Metric {
            metric: 111,
            target: 2,
        },
    };
    let group = BadgeGroup {
        id: "delve_badge".into(),
        tiers: vec![tier],
    };
    let mut object = libretrv_entity::ObjectBuilder::new("claimpoints").unwrap();
    object
        .set_in(0, 11, libretrv_entity::Val::Bool(true))
        .unwrap();
    let claim = Claim {
        kind: "claimpoints".into(),
        object: object.encode(),
        auto: true,
        points: 1,
        ..Claim::default()
    };
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: boards.into_iter().map(|b| (b.id, b)).collect(),
        };
        let rewards = [("delve_bronze".to_owned(), "badge_delve_bronze".to_owned())];
        let none: [((String, i64), String); 0] = [];
        content.badges = BadgeTable::from_parts(vec![group], rewards, none);
        content.claims = Claims::from_claims([("badge_delve_bronze".to_owned(), claim)]);
    });
    // The catalog gives the claims.
    let (classes, players) = (class_page(), PlayerBuilder::synthetic());
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    for (key, total) in [
        (progress::MASTERY_KEY, 1234),
        (progress::GEODE_MASTERY_KEY, 500),
    ] {
        let track = serde_json::json!({"level": 1, "xp": 0, "total": total});
        f.host
            .store_extra(&mut f.store, alice, key, &track)
            .unwrap();
    }
    let (mut to_alice, _) = f.join(1, alice, 41);
    let killed = |tags: &[&str]| Act::Killed {
        prefab: "zq_mob".into(),
        tags: tags.iter().map(|&tag| tag.to_owned()).collect(),
    };
    let delve = |kind, depth| Act::DelveCleared { kind, depth };
    let acts = [
        killed(&[libretrv_world::spawner::WORLD_BOSS_TAG]),
        killed(&[]),
        delve(DelveKind::Public, 7),
        delve(DelveKind::Public, 5),
        delve(DelveKind::Challenge, 3),
        Act::FiveStarCleared { in_time: true },
        Act::FiveStarCleared { in_time: false },
        Act::FiveStarWave { wave: 3 },
        Act::FiveStarWave { wave: 5 },
        Act::FiveStarWave { wave: 4 },
    ];
    for act in acts {
        f.host.registry.note_act(SessionId(1), act);
    }
    // Two Ultra Hydrakken clears (the built-in tower's floor 4), the first flawless.
    let cleared = [true, false].map(|flawless| Outgoing {
        to: SessionId(1),
        event: WorldEvent::FloorCleared {
            floor: 4,
            difficulty: Difficulty::Ultra,
            seconds: None,
            flawless,
        },
    });
    let now = Instant::now();
    f.host.route_engine(&mut f.store, cleared.to_vec(), now);
    f.host.think(&mut f.store, now + Duration::from_secs(1));
    f.host.write_tallies(&mut f.store, None);
    let rows: BTreeMap<i64, i64> = f.store.metrics().load(alice).unwrap().into_iter().collect();
    let metrics = [49, 52, 62, 86, 104, 109, 111, 113, 114, 116, 127, 128];
    let counted = metrics.map(|m| rows.get(&m).copied().unwrap_or_default());
    assert_eq!(counted, [1, 1, 2, 2, 1, 7, 2, 3, 1, 3, 3, 5]);
    let held = f.host.badges_of(&mut f.store, alice).unwrap();
    let delve = held.iter().find(|badge| badge.group == "delve_badge");
    assert_eq!(delve.and_then(|badge| badge.paid), Some(0));

    // Board 20 ranks the Geode mastery, board 100 the sum of both.
    let mut ask = |f: &mut Fixture, board| {
        drain(&mut to_alice);
        let ask = net_event::BoardAsk::Page(1, 10);
        let request = 1;
        let asked = net_event::BoardRequest {
            board,
            ask,
            request,
        };
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        let answer = wire::WorldLeaderboardEntries::from_raw(answer).unwrap();
        answer.unknown_6.map(libretrv_codec::F64Bits::to_f64)
    };
    assert_eq!(ask(&mut f, 20), Some(500.0));
    assert_eq!(ask(&mut f, 100), Some(1734.0));
}

/// Friends rank among themselves, and a favourite stays after a relog.
#[test]
fn friends_rank_among_themselves() {
    use libretrv_content::tables::{Board, BoardSource, LeaderboardTable};
    use libretrv_entity::{EntityView, Val};
    use libretrv_world::tower::Difficulty;
    let tower = Board {
        id: -1,
        name: String::new(),
        reset: 2,
        contest_only: false,
        tracking: 0,
        source: BoardSource::Tower {
            set: 0,
            difficulty: 0,
        },
    };
    let mastery = Board {
        id: 1,
        reset: 0,
        source: BoardSource::MetaExperience,
        ..tower.clone()
    };
    let mut f = heap_fixture_with(synthetic(), Vec::new(), |content| {
        content.leaderboards = LeaderboardTable {
            boards: [(-1, tower), (1, mastery)].into(),
        };
    });
    let [alice, bob, carol] = ["Alice", "Bob", "Carol"].map(|name| f.account(name));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let (_to_carol, _) = f.join(3, carol, 43);
    let cleared = [(1, 95.0), (2, 80.0), (3, 120.0)].map(|(n, seconds)| Outgoing {
        to: SessionId(n),
        event: WorldEvent::FloorCleared {
            floor: 1,
            difficulty: Difficulty::Normal,
            seconds: Some(seconds),
            flawless: false,
        },
    });
    f.host
        .route_engine(&mut f.store, cleared.to_vec(), Instant::now());
    let now = Instant::now();
    let mut ask = |f: &mut Fixture, name, params: &[Param]| {
        drain(&mut to_alice);
        let params = net_event::parse_params(&net_event::encode_params(params)).unwrap();
        let asked = net_event::board_request(name, &params).unwrap();
        f.host.board(&mut f.store, SessionId(1), asked, now);
        let answers = drain(&mut to_alice).into_iter();
        let answers = answers.filter(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let [answer] = &answers.collect::<Vec<_>>()[..] else {
            panic!("not one answer");
        };
        let answer = wire::WorldLeaderboardEntries::from_raw(answer).unwrap();
        (
            answer.unknown_4,
            answer.unknown_7,
            answer.records.expose().clone(),
        )
    };
    let records = |rows: &[(AccountId, f64, &str)]| {
        let mut records = u32::try_from(rows.len()).unwrap().to_le_bytes().to_vec();
        for (at, &(id, score, name)) in (1u8..).zip(rows) {
            records.push(u8::try_from(id.0 * 2).unwrap());
            records.extend(score.to_le_bytes());
            records.extend([at * 2, at * 2, u8::try_from(name.len()).unwrap()]);
            records.extend(name.as_bytes());
        }
        records
    };
    let page = [
        Param::Int64(-1),
        Param::Int(1),
        Param::Int(100),
        Param::Int64(500),
    ];
    let all = [
        (bob, 80.0, "Bob"),
        (alice, 95.0, "Alice"),
        (carol, 120.0, "Carol"),
    ];
    assert_eq!(
        ask(&mut f, net_event::GET_LEADERBOARD, &page),
        (Some(3), Some(2), records(&all))
    );
    let friends = [
        Param::Int64(-1),
        Param::List(vec![Param::Int64(carol.0)]),
        Param::Int64(501),
    ];
    let among = [(alice, 95.0, "Alice"), (carol, 120.0, "Carol")];
    assert_eq!(
        ask(&mut f, net_event::GET_LEADERBOARD_FRIENDS, &friends),
        (Some(2), Some(1), records(&among))
    );

    // A favourite told at once, then held across a relog, and gone after its untick.
    let favorites = |f: &mut Fixture, session| {
        let profile = f
            .host
            .own_profile(&mut f.store, SessionId(session))
            .unwrap();
        let ids = OwnIds {
            entity: 44,
            embedded: Vec::new(),
        };
        let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
        let view = EntityView::parse(&blob).unwrap();
        view.component(0x2d4).unwrap().get(0, 1)
    };
    drain(&mut to_alice);
    f.host.favorite(&mut f.store, SessionId(1), (9, true), now);
    let told = drain(&mut to_alice);
    let told = told.iter().flat_map(update_components).map(|c| c.0);
    assert_eq!(told.collect::<Vec<_>>(), [0x2d4]);
    f.host.leave(&mut f.store, SessionId(1));
    let _ = f.join(4, alice, 44);
    assert_eq!(favorites(&mut f, 4), Some(Val::List(vec![Val::I64(9)])));
    f.host.favorite(&mut f.store, SessionId(4), (9, false), now);
    f.host.leave(&mut f.store, SessionId(4));
    let _ = f.join(5, alice, 44);
    assert_eq!(favorites(&mut f, 5), Some(Val::List(Vec::new())));

    // boards.clear of Bob's time this week.
    let (ends, wall) = f.host.board_period(-1, false, true).unwrap();
    f.host.clear_board(-1, ends, Some(bob));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    f.store
        .metrics()
        .clear(admin, (-1, ends), Some(bob))
        .unwrap();
    let rows = f.host.ranked(&mut f.store, -1, wall).unwrap();
    let ids = rows.iter().map(|row| AccountId(row.id));
    assert_eq!(ids.collect::<Vec<_>>(), [alice, carol]);
    assert!(f.host.board_period(1, false, true).is_err());

    // Last week's stored row stands, though Alice's slot holds this week.
    let (before, inside) = f.host.board_period(-1, true, false).unwrap();
    let score = libretrv_store::Score {
        board: -1,
        period_ends: before,
        score: 70.0,
        at: inside,
    };
    f.store
        .metrics()
        .upsert(&[], &[(alice, vec![score])])
        .unwrap();
    let rows = f.host.ranked(&mut f.store, -1, inside).unwrap();
    let rows = rows.iter().map(|row| (AccountId(row.id), row.score));
    assert_eq!(rows.collect::<Vec<_>>(), [(alice, 70.0)]);
}
