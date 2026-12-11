//! The rested pool through the world host (`libretrv_world::rested`, data/tuning.yaml
//! `xp.rested`): its step on a kill, its pause in the hub and its refill away.

use libretrv_world::data::Data;

use super::*;

/// Alice's class experience from a fae spawned beside her and killed, processed by `now`.
fn a_kill(f: &mut Fixture, alice: AccountId, now: Instant) -> u64 {
    let at = fae_beside(f, alice);
    f.moved(1, [at[0] - 1.0, at[1], at[2]]);
    let before = total(f);
    let (_, killed) = f.host.kill_mobs(alice, 2.0, false).unwrap();
    assert_eq!(killed.len(), 1);
    for ms in [40, 80, 120] {
        f.host.think(&mut f.store, now + Duration::from_millis(ms));
    }
    total(f) - before
}

/// Every class experience of session 1's player.
fn total(f: &Fixture) -> u64 {
    let progress = f.host.registry().player_progress(SessionId(1)).unwrap();
    progress.values().map(|class| class.total()).sum()
}

/// A Novice world as the fixture's world for its joins.
fn adventure(f: &mut Fixture) {
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let novice = libretrv_world::worlds::ZoneLevel::NOVICE;
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, novice, Some(42));
    f.hub = hosted.unwrap().world.id;
}

/// A Novice kill's experience at the Experience Gain of `percent`.
fn paid(percent: f64) -> u64 {
    let xp = &Data::builtin().tuning().xp;
    u64::from(xp.slowed(f64::from(xp.kill[0]) * (1.0 + percent / 100.0)))
}

/// A new account's pool is full: its kill pays ×3 (+200 %), and after 10 minutes of play ×2.67
/// (+167 %).
#[test]
fn a_full_pool_pays_a_kill_three_times_and_two_and_two_thirds_after_ten_minutes() {
    let mut f = Fixture::new();
    adventure(&mut f);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let now = Instant::now();
    assert_eq!(a_kill(&mut f, alice, now), paid(200.0));
    let later = now + Duration::from_secs(600);
    f.host.follow_rested(&mut f.store, later);
    assert_eq!(a_kill(&mut f, alice, later), paid(167.0));
    drain(&mut to_alice);
}

/// 30 minutes in the hub drain nothing and pay nothing: the pool is full at the next world's
/// kill.
#[test]
fn thirty_minutes_in_the_hub_drain_nothing() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let _ = f.join(1, alice, 41);
    let later = Instant::now() + Duration::from_secs(30 * 60);
    f.host.follow_rested(&mut f.store, later);
    let shown = (f.host).set_rested(&mut f.store, Actor::server(), alice, None);
    let shown = shown.unwrap();
    assert!(shown.paused && shown.online);
    assert_eq!(shown.left_ms, 60 * 60_000);
    f.host.leave(&mut f.store, SessionId(1));
    adventure(&mut f);
    let _ = f.join(1, alice, 41);
    assert_eq!(a_kill(&mut f, alice, later), paid(200.0));
}

/// 12 hours away refill a spent pool to its 60 minutes.
#[test]
fn twelve_hours_away_refill_a_spent_pool() {
    let mut f = Fixture::new();
    adventure(&mut f);
    let alice = f.account("Alice");
    let _ = f.join(1, alice, 41);
    let spent = (f.host).set_rested(&mut f.store, Actor::server(), alice, Some(0));
    assert_eq!(spent.unwrap().left_ms, 0);
    let now = Instant::now();
    assert_eq!(a_kill(&mut f, alice, now), paid(0.0));
    f.host.leave(&mut f.store, SessionId(1));
    let wall = f.host.registry.wall_ms(Instant::now());
    let away = 12 * 3_600_000;
    f.host.registry.set_wall_clock(Instant::now(), wall + away);
    let _ = f.join(1, alice, 41);
    // Full at the join, less the moments of play since.
    let shown = (f.host).set_rested(&mut f.store, Actor::server(), alice, None);
    assert!(60 * 60_000 - shown.unwrap().left_ms < 1_000);
    assert_eq!(a_kill(&mut f, alice, Instant::now()), paid(200.0));
}
