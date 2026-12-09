//! A run's records (D6c, `delves::records`): run 1's three boss deaths, its vault and its key,
//! then a tier stopped by its timer, on a test clock, as the boss-death hook's step tells them.

use libretrv_content::tables::{
    Board, BoardSource, Claim, Claims, LeaderboardTable, StarBarTiers, player_metric,
};
use libretrv_entity::{Change, ComponentView, EntityView, Obj, ObjectBuilder, Val};
use libretrv_world::delves::later::What;
use libretrv_world::delves::records::RecordsStep;
use libretrv_world::delves::service::{Requirement, TierRecord};
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::delves::{DelveData, DelveOrder};

use super::*;
use crate::world::content::OwnIds;
use crate::world::host::star_bar::DailySet;

/// Wednesday 2026-11-04 12:00 UTC; the game day ends on Thursday at 11:00.
const WEDNESDAY: i64 = 1_793_793_600_000;
/// Run 1's first tier began here (ours).
const W: i64 = WEDNESDAY + 10_000;

/// The own `wire` bodies `frames` carry, each with its frame's index.
fn own(frames: &[Vec<RawMessage>], wire: u64) -> Vec<(usize, Vec<u8>)> {
    let updates = frames.iter().enumerate().flat_map(|(at, frame)| {
        let own = frame.iter().filter(|message| {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && message.field(0).and_then(|f| f.value.as_int()) == Some(41)
        });
        own.flat_map(update_components).map(move |part| (at, part))
    });
    let bodies = updates.filter(|(_, (got, _))| *got == wire);
    bodies.map(|(at, (_, body))| (at, body)).collect()
}

/// A delta's fields of section 0, each read.
fn fields(wire: u64, body: &[u8]) -> Vec<(u64, Option<Val>)> {
    let view = ComponentView::parse_delta(wire, body).unwrap();
    let nums = view.fields(0).into_iter();
    nums.map(|num| (num, view.get(0, num))).collect()
}

/// A 0x272 record {seconds, depth, ms}.
fn best(seconds: f32, depth: i64, at: i64) -> Val {
    let record = Obj::new().with(0, Val::F64(f64::from(seconds)));
    Val::Obj(record.with(1, Val::Int(depth)).with(2, Val::I64(at)))
}

/// The private run's three boss deaths at 23-25 (OBSERVED times, gap-2-2 §1.7), the vault at
/// the third and the key, then a tier its timer stopped: each a +10 star bar, the second filling a
/// 30-star bar with GrantStarBarRewards in its frame; karma 66/67 +1 each, the stopped tier's too;
/// the own 0x272 f4 new then patched, f3's two keys and f2's two entries at the vault, f3 set on
/// both by the key, none at the stopped tier; DelveDepth 2014 = 23.84250073522238 for t 267.905,
/// left as it was by the stopped tier while QuestsCompleted and DungeonsRank3Completed still move;
/// `Act::DelveCleared` once a tier; and the record kept and shown at the next entry.
#[test]
fn a_runs_boss_deaths_write_the_star_bar_karma_0x272_boards_and_metrics() {
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let paid = Claim {
        kind: "ClaimPrefab".into(),
        points: 500,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let tiers = (1..=5).map(|n| (format!("zq_bar_{n}"), format!("zq_bar_patron_{n}")));
    content.star_bar = StarBarTiers {
        tiers: tiers.collect(),
    };
    content.claims = Claims::from_claims([("zq_bar_1".to_owned(), paid)]);
    let board = |id, reset, tracking, source| Board {
        id,
        name: String::new(),
        reset,
        contest_only: false,
        tracking,
        source,
    };
    let boards = [
        board(2014, 2, 0, BoardSource::DelveDepth { kind: 1 }),
        board(4, 0, 0, BoardSource::PlayerMetric { metric: 7 }),
        board(21002, 2, 1, BoardSource::PlayerMetric { metric: 45 }),
    ];
    content.leaderboards = LeaderboardTable {
        boards: boards.into_iter().map(|b| (b.id, b)).collect(),
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    // The store's catalog, which pays a fill's claim.
    let players = crate::world::content::PlayerBuilder::synthetic();
    let store_data = crate::world::content::StoreData::builtin();
    let content = f.host.registry().content();
    let catalog = crate::world::content::Catalog::load(class_page(), store_data, content, &players);
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let start = Instant::now();
    f.host.registry.set_wall_clock(start, WEDNESDAY);
    let alice = f.account("Alice");
    let karma = serde_json::json!({"DelveCompletionMinor": 284, "DelveCompletionMajor": 292});
    let kept = (f.host).store_extra(
        &mut f.store,
        alice,
        super::super::lootbox::KARMA_KEY,
        &karma,
    );
    kept.unwrap();
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice]);
    let hosted = f.host.serve_delve(&mut f.store, &order, 7, WEDNESDAY);
    let world = hosted.unwrap().world.id;
    f.hub = world;
    let (mut to_alice, _) = f.join(1, alice, 41);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let stars = DailySet {
        stars: Some(30),
        ..DailySet::default()
    };
    (f.host.set_daily(&mut f.store, admin, alice, stars)).unwrap();
    let metric = |name| player_metric(name).unwrap() as usize;
    let counts = |f: &Fixture| {
        let tally = f.host.members[&SessionId(1)].tally.as_ref().unwrap();
        let names = [
            "QuestsCompleted",
            "DungeonsRank3Completed",
            "PrivateDelvesCompleted",
            "DelvesCompleted",
        ];
        names.map(|name| tally.values()[metric(name)])
    };
    let before = counts(&f);
    let moved = |f: &Fixture| {
        let now = counts(f);
        [0, 1, 2, 3].map(|i| now[i] - before[i])
    };
    // Steps the world takes at once, the host's think that runs them, and its frames.
    let run = |f: &mut Fixture, to: &mut OutboxReader, at: Instant, steps: &[RecordsStep]| {
        let delve = f.host.registry.delve_mut(world).unwrap();
        for &step in steps {
            delve.later_mut().push(at, What::Records(step));
        }
        drain(to);
        f.host.think(&mut f.store, at);
        drain_frames(to)
    };
    // Tier n's record as D3b leaves it at its boss's death: T.f0, T.f3 and the f3 phase.
    let die = |f: &mut Fixture, n: u32, (from, to): (i64, i64), phase: Requirement| {
        let delve = f.host.registry.delve_mut(world).unwrap();
        let state = delve.service_mut().state_mut();
        if state.tiers.len() <= n as usize {
            state.tiers.push(TierRecord {
                tier: i64::from(n),
                ..TierRecord::default()
            });
        }
        let tier = &mut state.tiers[n as usize];
        (tier.path_start_ms, tier.boss_end_ms) = (from, to);
        state.requirement = Some(phase);
    };
    let karma = |n: i64| {
        let entry = |key: &str, count| {
            Val::Obj(
                Obj::new()
                    .with(0, Val::Str(key.into()))
                    .with(1, Val::Int(count)),
            )
        };
        let list = vec![
            entry("DelveCompletionMajor", 292 + n),
            entry("DelveCompletionMinor", 284 + n),
        ];
        vec![(0, Some(Val::List(list)))]
    };
    let bar = |frames: &[Vec<RawMessage>]| {
        let bars = own(frames, protocol::STAR_BAR_COMPONENT).into_iter();
        bars.map(|(at, body)| (at, fields(protocol::STAR_BAR_COMPONENT, &body)))
            .collect::<Vec<_>>()
    };
    let records = |frames: &[Vec<RawMessage>]| own(frames, 0x272);
    let karmas = |frames: &[Vec<RawMessage>]| {
        let karmas = own(frames, protocol::KARMA).into_iter();
        karmas
            .map(|(_, body)| fields(protocol::KARMA, &body))
            .collect::<Vec<_>>()
    };
    let patch = |body: &[u8], num| {
        let view = ComponentView::parse_delta(0x272, body).unwrap();
        let patch = view.patch(0, num).unwrap();
        (patch.count, patch.entries)
    };
    // The own score of board 2014's answer.
    let ask = |f: &mut Fixture, to: &mut OutboxReader, at: Instant, request| {
        drain(to);
        let asked = net_event::BoardRequest {
            board: 2014,
            ask: net_event::BoardAsk::Page(1, 10),
            request,
        };
        f.host.board(&mut f.store, SessionId(1), asked, at);
        let mut answers = drain(to).into_iter();
        let answer = answers.find(|m| m.type_id == wire::WorldLeaderboardEntries::TYPE_ID);
        let answer = wire::WorldLeaderboardEntries::from_raw(&answer.unwrap()).unwrap();
        answer.unknown_6.map(libretrv_codec::F64Bits::to_f64)
    };
    let (t0, t1, t2) = (
        (W, W + 267_905),
        (W + 284_256, W + 448_820),
        (W + 465_171, W + 635_435),
    );
    let mut at = start;
    let mut next = || {
        at += Duration::from_millis(1_100);
        at
    };

    // T23: +10, karma +1/+1, f4 key 3 new {267.905, 23, T.f3}; 2014 = 23.84250073522238.
    die(&mut f, 0, t0, Requirement::post_boss_continue());
    let frames = run(&mut f, &mut to_alice, next(), &[RecordsStep::Tier(0)]);
    assert_eq!(bar(&frames), [(0, vec![(0, Some(Val::Int(40)))])]);
    assert_eq!(karmas(&frames), [karma(1)]);
    let [(_, body)] = &records(&frames)[..] else {
        panic!("one 0x272");
    };
    let first = best(267.905, 23, t0.1);
    assert_eq!(patch(body, 4), (1, vec![(3, Change::Replace(first))]));
    assert_eq!(
        ask(&mut f, &mut to_alice, next(), 1),
        Some(23.842_500_735_222_38)
    );
    assert_eq!(moved(&f), [1; 4]);

    // T24 fills the bar: GrantStarBarRewards, 0x148 {f0 0, f5 the next tier, f6 1} (no f2), and
    // the records, in one frame; f4 key 3 patched.
    die(&mut f, 1, t1, Requirement::post_boss_continue());
    let frames = run(&mut f, &mut to_alice, next(), &[RecordsStep::Tier(1)]);
    let tier = Some(Val::Str("zq_bar_2".into()));
    let filled = vec![(0, Some(Val::Int(0))), (5, tier), (6, Some(Val::Int(1)))];
    let [(frame, shown)] = &bar(&frames)[..] else {
        panic!("one 0x148");
    };
    assert_eq!(shown, &filled);
    assert!(frames[*frame].contains(&protocol::star_bar_filled(41)));
    let [(at_records, body)] = &records(&frames)[..] else {
        panic!("one 0x272");
    };
    assert_eq!(at_records, frame);
    let second = best(164.564, 24, t1.1);
    assert_eq!(patch(body, 4), (1, vec![(3, Change::Update(second))]));
    assert_eq!(moved(&f), [2; 4]);

    // T25, a vault tier: f4 patched, f3 keys 2 and 3 new {635.435, 25}; the heavy chest's f2
    // entries {f1 0, f2 T.f3} and {f1 1, f2 T.f3}, index 0 left out.
    let data = &DelveData::builtin().plan;
    assert!(
        f.host
            .registry
            .delve_mut(world)
            .unwrap()
            .plans_mut()
            .get(data, 2)
            .vault
    );
    die(&mut f, 2, t2, Requirement::post_boss_continue());
    let steps = [RecordsStep::Tier(2), RecordsStep::Vault(2)];
    let frames = run(&mut f, &mut to_alice, next(), &steps);
    assert_eq!(bar(&frames), [(0, vec![(0, Some(Val::Int(10)))])]);
    let [(_, tier), (_, vault)] = &records(&frames)[..] else {
        panic!("two 0x272");
    };
    let third = best(170.264, 25, t2.1);
    assert_eq!(patch(tier, 4), (1, vec![(3, Change::Update(third))]));
    let three = best(635.435, 25, t2.1);
    let both = vec![
        (2, Change::Replace(three.clone())),
        (3, Change::Replace(three)),
    ];
    assert_eq!(patch(tier, 3), (2, both));
    let entry = |kind| {
        let entry = Obj::new().with(1, Val::Int(kind));
        Val::Obj(entry.with(2, Val::I64(t2.1)))
    };
    assert_eq!(
        fields(0x272, vault),
        [(2, Some(Val::List(vec![entry(0), entry(1)])))]
    );
    assert_eq!(moved(&f), [3; 4]);

    // The key: f3 set on both entries of index 0.
    let opener = [RecordsStep::Opened(SessionId(1))];
    let frames = run(&mut f, &mut to_alice, next(), &opener);
    let [(_, body)] = &records(&frames)[..] else {
        panic!("one 0x272");
    };
    let opened = Change::Update(Val::Obj(Obj::new().with(3, Val::Bool(true))));
    assert_eq!(patch(body, 2), (2, vec![(0, opened.clone()), (1, opened)]));

    // T26 stopped by its timer: +10 and karma, no 0x272, no 2014 post; its counts still move.
    let t3 = (W + 652_000, W + 906_300);
    die(&mut f, 3, t3, Requirement::post_boss_stopped());
    let frames = run(&mut f, &mut to_alice, next(), &[RecordsStep::Tier(3)]);
    assert_eq!(bar(&frames), [(0, vec![(0, Some(Val::Int(20)))])]);
    assert_eq!(karmas(&frames), [karma(4)]);
    assert!(records(&frames).is_empty());
    assert_eq!(
        ask(&mut f, &mut to_alice, next(), 2),
        Some(25.874_440_508_578_765)
    );
    assert_eq!(moved(&f), [4; 4]);

    // Kept: the completions, the deepest, the week's 2014 best; the next entry's 0x272 shows them.
    let record = DelveRecord::load(&mut f.store, alice).unwrap();
    let done = (record.completions.minor, record.completions.major);
    assert_eq!((done, record.deepest.private), ((4, 4), 26));
    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let ids = OwnIds {
        entity: 41,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let shown = entity.component(0x272).unwrap();
    let third = best(170.264, 25, t2.1);
    assert_eq!(shown.get(0, 4), Some(Val::Map(vec![(3, third)])));
    let opened = |kind| {
        let Val::Obj(entry) = entry(kind) else {
            unreachable!()
        };
        Val::Obj(entry.with(3, Val::Bool(true)))
    };
    assert_eq!(shown.get(0, 2), Some(Val::List(vec![opened(0), opened(1)])));
}
