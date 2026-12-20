//! Counters written and game days counted.

use super::*;

/// A fixture whose content holds [`HEAP`] and its compost (the built-in lootboxes.yaml).
fn heap_fixture() -> Fixture {
    heap_fixture_with(synthetic(), Vec::new(), |_| {})
}

/// A player's kills and box opens are counted in memory and written every 15 s (data/metrics.yaml),
/// and at its leave.
#[test]
fn counters_flush_every_15_s() {
    let mut f = heap_fixture();
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    let start = Instant::now();
    let at = |s| start + Duration::from_secs(s);
    f.host.flush_due(&mut f.store, start);
    let mut batch = start;
    // Faes beside Alice, `count` at a time, struck by her class ability until none is hit.
    let mut kill = |f: &mut Fixture, mut count: usize| {
        while count > 0 {
            f.step(1, [0.0; 3]);
            let spawned = f.host.spawn_objects(alice, mob("fae"), count.min(5), ROLE);
            count -= spawned.unwrap().entities.len();
            f.step(1, [2.5, 0.0, 0.0]);
            let strike = |f: &mut Fixture| {
                f.host
                    .strike(&mut f.store, SessionId(1), Strike::Ability, None, batch)
            };
            let strikes = (0..10).take_while(|_| strike(f) > 0).count();
            assert!(strikes < 10, "faes still alive");
            batch += Duration::from_secs(1);
            f.host.think(&mut f.store, batch);
        }
    };
    // EnemyKills (1) and BoxesOpened (12); the entry's game day was written at once.
    let stored = |f: &mut Fixture| {
        let rows = f.store.metrics().load(alice).unwrap().into_iter();
        rows.filter(|(metric, _)| [1, 12].contains(metric))
            .collect::<Vec<_>>()
    };
    kill(&mut f, 100);
    open_heap(&mut f, alice, 1);
    f.host.flush_due(&mut f.store, at(14));
    assert_eq!(stored(&mut f), []);
    f.host.flush_due(&mut f.store, at(15));
    assert_eq!(stored(&mut f), [(1, 100), (12, 1)]);
    kill(&mut f, 2);
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(stored(&mut f), [(1, 102), (12, 1)]);
}

/// A game day counts once at the entry and across 11:00 UTC.
#[test]
fn game_day_counts_once() {
    use libretrv_entity::{Change, EntityView, UpdateView, Val};
    const DAYS: [usize; 3] = [13, 14, 15];
    let mut f = heap_fixture();
    // Wednesday 2026-11-04 12:00 UTC.
    const WEDNESDAY: i64 = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let alice = f.account("Alice");
    // DaysLoggedIn, ConsecutiveDaysLoggedIn and MaxConsecutiveDaysLoggedIn at an entry.
    let shown = |f: &mut Fixture, session: u64, entity: u64| -> Vec<Val> {
        let profile = f
            .host
            .own_profile(&mut f.store, SessionId(session))
            .unwrap();
        let embedded = Vec::new();
        let blob = f
            .host
            .entry
            .players()
            .own(&profile, &OwnIds { entity, embedded }, 7);
        let blob = blob.unwrap();
        let entity = EntityView::parse(&blob).unwrap();
        let metrics = entity.component(protocol::METRICS_COMPONENT).unwrap();
        let Some(Val::List(values)) = metrics.get(0, 0) else {
            panic!("no counters");
        };
        DAYS.map(|m| values[m].clone()).to_vec()
    };
    // The 0x1F2 deltas told, each `(index, value)`.
    let told = |to: &mut OutboxReader| -> Vec<Vec<(u64, Val)>> {
        let updates = drain(to).into_iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let deltas = updates.filter_map(|message| {
            let run = message.field(1)?.value.as_bytes()?.to_vec();
            let update = UpdateView::parse(&run).ok()?;
            let patch = update.component(protocol::METRICS_COMPONENT)?.patch(0, 0)?;
            let set = patch
                .entries
                .into_iter()
                .map(|(index, change)| match change {
                    Change::Update(value) | Change::Replace(value) => (index, value),
                });
            Some(set.collect())
        });
        deltas.collect()
    };
    let (_, _) = f.join(1, alice, 41);
    assert_eq!(shown(&mut f, 1, 41), [1, 1, 1].map(Val::Int));
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(2, alice, 42);
    assert_eq!(shown(&mut f, 2, 42), [1, 1, 1].map(Val::Int));

    // In the world from before 11:00 UTC on Thursday to after it.
    let start = Instant::now();
    f.host.think(&mut f.store, start);
    drain(&mut to_alice);
    let thursday = WEDNESDAY + 23 * 3_600_000;
    f.host.registry.set_wall_clock(Instant::now(), thursday);
    f.host.think(&mut f.store, start + Duration::from_secs(2));
    let deltas = told(&mut to_alice);
    let [delta] = &deltas[..] else {
        panic!("one 0x1F2 delta, not {}", deltas.len());
    };
    for metric in DAYS {
        assert!(delta.contains(&(metric as u64, Val::Int(2))), "{delta:?}");
    }
    f.host.leave(&mut f.store, SessionId(2));
    let (mut to_alice, _) = f.join(3, alice, 43);
    assert_eq!(shown(&mut f, 3, 43), [2, 2, 2].map(Val::Int));

    // BoxesOpened (12).
    drain(&mut to_alice);
    open_heap(&mut f, alice, 3);
    f.host.think(&mut f.store, start + Duration::from_secs(4));
    assert_eq!(told(&mut to_alice), [vec![(12, Val::Int(1))]]);
}
