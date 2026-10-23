//! Combat and the tick (docs/refactor.md step 5.2): players' strikes wear mobs down and kill them,
//! in a PvP world players hit each other down to a knockout, mobs' swings cost players health that
//! comes back, and worn blocks regrow. troved turns these events into messages; the tests read
//! the events.

use std::time::{Duration, Instant};

use trove_store::WorldId;
use trove_world::combat::{
    ABILITY_FACTOR, MOB_HIT_SHARE, PLAYER_DAMAGE, PVP_HIT_SHARE, REGEN_PERIOD, REMOVE_AFTER_DEATH,
};
use trove_world::mobs::TICK;
use trove_world::wear::REGROW_AFTER;
use trove_world::{
    BlockPos, EntityId, HitKind, MobSeed, Position, Rotation, SessionId, Strike, WorldEvent,
};

use crate::common::{Harness, SURFACE, recipients, server, to};

/// A mob's health at birth in these tests, the hub fae's (OBSERVED in S1's births).
const HEALTH: f64 = 1100.0;

/// A fae spawned beside the player of session 1 at `now`, the world's next entity after its
/// players: where it stands.
fn fae_beside(t: &mut Harness, now: Instant) -> (EntityId, [f32; 3]) {
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), MobSeed::new("fae", HEALTH), 1, now)
        .unwrap();
    (spawned.mobs[0].entity, spawned.mobs[0].position)
}

fn step(t: &mut Harness, session: u64, at: [f32; 3]) {
    t.registry
        .move_player(
            SessionId(session),
            Position::new(at[0], at[1], at[2]),
            Rotation::default(),
        )
        .unwrap();
}

/// Every player sees everyone: no hidden player (troved hides its hidden puppets from clients).
fn everyone(_: EntityId) -> bool {
    true
}

#[test]
fn swings_wear_a_mob_down_kill_it_and_it_goes_away() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let now = Instant::now();
    let (mob, at) = fae_beside(&mut t, now);
    // Alice steps west of it, within reach.
    step(&mut t, 1, [at[0] - 1.5, at[1], at[2]]);
    let (east, west) = (std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
    // Facing away she misses; a class ability hits at any angle; a shot along +x hits.
    let missed = t
        .registry
        .strike(
            SessionId(1),
            Strike::Swing { yaw: Some(west) },
            now,
            &everyone,
        )
        .unwrap();
    assert_eq!((missed.hits, missed.events.len()), (0, 0));
    let mut health = HEALTH;
    let mut hits = 0;
    loop {
        let strike = match hits {
            0 => Strike::Ability,
            1 => Strike::Shot {
                origin: [at[0] - 1.5, at[1] + 1.5, at[2]],
                direction: [1.0, 0.0, 0.0],
            },
            _ => Strike::Swing { yaw: Some(east) },
        };
        let outcome = t
            .registry
            .strike(SessionId(1), strike, now, &everyone)
            .unwrap();
        assert_eq!(outcome.hits, 1);
        hits += 1;
        // Both players are told the same hit.
        assert_eq!(to(&outcome.events, 1), to(&outcome.events, 2));
        let [
            WorldEvent::MobHit {
                mob: hit,
                attacker,
                kind,
                health_after,
                died,
                provoked,
                amount,
                critical,
                stopped,
                ..
            },
        ] = to(&outcome.events, 1)[..]
        else {
            panic!("one hit on the mob: {:?}", outcome.events);
        };
        assert_eq!(
            (hit, attacker, kind),
            (mob, EntityId(1), HitKind::of(strike))
        );
        let factor = if kind == HitKind::Ability {
            ABILITY_FACTOR
        } else {
            1.0
        };
        let base = PLAYER_DAMAGE * factor;
        assert_eq!(amount, if critical { base * 1.5 } else { base });
        assert_eq!(health_after, (health - amount).max(0.0));
        // The first hit provokes it; it stood still, so it stops nowhere.
        assert_eq!(provoked, hits == 1);
        assert_eq!(stopped, None);
        health = health_after;
        if died {
            assert_eq!(health, 0.0);
            break;
        }
        assert!(hits < 10, "{health} health left and still alive");
    }
    // A dead mob takes no more hits and goes away REMOVE_AFTER_DEATH after the blow.
    let after = t
        .registry
        .strike(SessionId(1), Strike::Ability, now, &everyone)
        .unwrap();
    assert_eq!(after.hits, 0);
    assert!(t.registry.tick(now + REMOVE_AFTER_DEATH / 2).is_empty());
    assert_eq!(t.hub().mob_count(), 1, "dead, not yet gone");
    let gone = t.registry.tick(now + REMOVE_AFTER_DEATH);
    for session in [1, 2] {
        assert_eq!(
            to(&gone, session),
            [WorldEvent::MobRemoved { mob, position: at }]
        );
    }
    assert_eq!(t.hub().mob_count(), 0);
    // A shot from away from the shooter hits nothing.
    let (other, at) = fae_beside(&mut t, now);
    let far = t
        .registry
        .strike(
            SessionId(1),
            Strike::Shot {
                origin: [at[0] - 1.5, at[1] + 10.0, at[2]],
                direction: [1.0, 0.0, 0.0],
            },
            now,
            &everyone,
        )
        .unwrap();
    assert_eq!(far.hits, 0);
    assert!(t.hub().mob(other).is_some());
}

#[test]
fn in_a_pvp_world_players_hit_each_other_down_to_a_knockout() {
    let mut t = Harness::new();
    let (alice, bob, carol) = (t.account("Alice"), t.account("Bob"), t.account("Carol"));
    // Entities 1, 2 and 3, each with the default maximum of 1,000.
    t.join(1, alice);
    t.join(2, bob);
    t.join(3, carol);
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    step(&mut t, 3, [spawn.x, spawn.y, spawn.z + 2.0]);
    let now = Instant::now();
    // Alice does not see Carol (troved: a hidden puppet), so Carol is never her target.
    let unseen = |entity: EntityId| entity != EntityId(3);
    // PvE: an ability within reach of Bob does nothing to him.
    let pve = t
        .registry
        .strike(SessionId(1), Strike::Ability, now, &unseen)
        .unwrap();
    assert_eq!((pve.hits, pve.events.len()), (0, 0));

    // PvP on: the ability costs Bob twice PVP_HIT_SHARE, half again on a critical hit, and
    // every player of the world is told.
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, now, &unseen)
        .unwrap();
    assert_eq!(hit.hits, 1);
    assert_eq!(
        recipients(&hit.events).into_iter().collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let [
        WorldEvent::PlayerHurt {
            victim,
            attacker,
            kind,
            health_after,
            amount,
            critical,
            knocked_out,
        },
    ] = to(&hit.events, 3)[..]
    else {
        panic!("one hurt player: {:?}", hit.events);
    };
    let share = PVP_HIT_SHARE * ABILITY_FACTOR * if critical { 1.5 } else { 1.0 };
    assert_eq!(
        (victim, attacker, kind, knocked_out),
        (EntityId(2), EntityId(1), HitKind::Ability, false)
    );
    assert_eq!(amount, 1000.0 * share);
    assert_eq!(health_after, 1000.0 - amount);
    assert!(
        health_after == 840.0 || health_after == 760.0,
        "{health_after}"
    );
    let bob_health = t.registry.player_health(SessionId(2)).unwrap();
    assert_eq!(bob_health.now, health_after);
    assert_eq!(bob_health.regen_at, Some(now + REGEN_PERIOD));
    // Carol stood within reach, unseen, and took nothing.
    let carol_health = t.registry.player_health(SessionId(3)).unwrap();
    assert_eq!(carol_health.now, carol_health.max);

    // More hits until a knockout: Bob's health shows 1, then he is whole again and goes to the
    // spawn.
    let mut knocked = false;
    for _ in 0..10 {
        let hit = t
            .registry
            .strike(SessionId(1), Strike::Ability, now, &unseen)
            .unwrap();
        let told = to(&hit.events, 2);
        if let [
            WorldEvent::PlayerHurt {
                health_after,
                knocked_out: true,
                ..
            },
            WorldEvent::Knockout {
                victim,
                health,
                spawn: back,
            },
        ] = told[..]
        {
            assert_eq!(health_after, 1.0);
            assert_eq!((victim, health, back), (EntityId(2), 1000.0, spawn));
            // Every player is told both, in that order.
            assert_eq!(to(&hit.events, 1), told);
            assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 1000.0);
            knocked = true;
            break;
        }
    }
    assert!(knocked, "no knockout within ten hits");

    // Switched off, hits stop.
    t.registry
        .set_pvp(&mut t.store, server(), hub, false, None)
        .unwrap();
    let off = t
        .registry
        .strike(SessionId(1), Strike::Ability, now, &unseen)
        .unwrap();
    assert_eq!(off.hits, 0);
}

#[test]
fn a_mobs_hits_cost_a_player_health_that_comes_back() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let (mob, at) = fae_beside(&mut t, start);
    step(&mut t, 1, [at[0] - 1.0, at[1], at[2]]);
    // Three seconds next to it: it swings, and each hit costs 3 % of the maximum (the health
    // comes back a little between two swings).
    let mut now = start;
    let mut healths = Vec::new();
    while now < start + Duration::from_secs(3) {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            if let WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                health_after,
                amount,
                critical,
                knocked_out,
            } = event
            {
                assert_eq!((victim, attacker, kind), (EntityId(1), mob, HitKind::Mob));
                assert_eq!((critical, knocked_out), (false, false));
                assert!((amount - 1000.0 * MOB_HIT_SHARE).abs() < 1e-9);
                healths.push(health_after);
            }
        }
    }
    assert!(healths.len() >= 2, "{healths:?}");
    assert_eq!(healths[0], 970.0);
    assert!(healths.windows(2).all(|pair| pair[1] < pair[0]));
    // Far away, health comes back by 1 % every REGEN_PERIOD up to the maximum, then rests.
    step(&mut t, 1, [at[0] + 200.0, at[1], at[2]]);
    let mut regen = Vec::new();
    let until = now + REGEN_PERIOD * 20;
    while now < until {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            if let WorldEvent::HealthRegenerated {
                entity,
                health,
                full,
            } = event
            {
                assert_eq!(entity, EntityId(1));
                assert_eq!(full, health == 1000.0);
                regen.push(health);
            }
        }
    }
    assert!(regen.windows(2).all(|pair| pair[1] > pair[0]), "{regen:?}");
    assert_eq!(regen.last(), Some(&1000.0));
    assert!(regen.len() <= 10);
    assert_eq!(t.registry.player_health(SessionId(1)).unwrap().now, 1000.0);
}

#[test]
fn damaged_blocks_regrow_unless_they_go() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let hub = t.hub;
    let start = Instant::now();
    // Stone of 1,200 (mining.md section 2.1), 100 a hit, as troved works the hits out.
    let stone = BlockPos::new(40, SURFACE - 1, 40);
    assert_eq!(t.registry.wear_block(hub, stone, 1200, 100, start), 100);
    // Another hit 3 s later, then 5 s of quiet: the whole damage regrows in one step, to both.
    let later = start + Duration::from_secs(3);
    assert_eq!(t.registry.wear_block(hub, stone, 1200, 100, later), 100);
    assert_eq!(t.hub().block_wear(stone), 200);
    assert!(
        t.registry.tick(start + REGROW_AFTER).is_empty(),
        "five seconds after the first hit is not five after the last"
    );
    let regrown = t.registry.tick(later + REGROW_AFTER);
    for session in [1, 2] {
        assert_eq!(
            to(&regrown, session),
            [WorldEvent::BlockRegrown {
                pos: stone,
                damage: 200
            }]
        );
    }
    assert_eq!(t.hub().block_wear(stone), 0);
    // A block hit and then taken away does not regrow.
    t.registry.wear_block(hub, stone, 1200, 100, later);
    t.registry.forget_wear(hub, stone);
    assert!(t.registry.tick(later + REGROW_AFTER * 2).is_empty());
    // The hit is at most what the block has left, and a world not loaded wears nothing.
    let grass = BlockPos::new(41, SURFACE, 40);
    assert_eq!(t.registry.wear_block(hub, grass, 50, 100, later), 50);
    assert_eq!(t.registry.wear_block(hub, grass, 50, 100, later), 0);
    assert_eq!(
        t.registry.wear_block(WorldId(404), grass, 50, 100, later),
        0
    );
}
