//! Combat and the tick: players' strikes wear mobs down and kill them, and in a PvP world players
//! hit each other down to a death. Mobs' swings cost players health that comes back and can kill
//! them. A dead player is out of the fight until its respawn (in its next world too, after a
//! transfer), and worn blocks regrow.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::DamageInfo;
use libretrv_store::{WorldId, WorldKind};
use libretrv_world::combat::{CRITICAL_HIT_CHANCE, DOUBLE_HIT_CHANCE};
use libretrv_world::mobs::TICK;
use libretrv_world::progress::Progress;
use libretrv_world::{
    BlockPos, EntityId, Health, HitKind, PlayerSeed, Position, RespawnRefusal, Rotation, SessionId,
    Strike, WorldEvent, WorldTarget,
};

use crate::common::{
    Harness, SURFACE, firefly_attack, flat_hit, install_root, joined_entity, mob, recipients,
    server, to, tuning,
};

/// A mob's health at birth in these tests, the hub fae's (as in the first capture's births).
const HEALTH: f64 = 1100.0;

/// A fae spawned beside the player of session 1 at `now`, the world's next entity after its
/// players: where it stands.
fn fae_beside(t: &mut Harness, now: Instant) -> (EntityId, [f32; 3]) {
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), mob("fae", HEALTH), 1, now)
        .unwrap();
    (spawned.mobs[0].entity, spawned.mobs[0].position)
}

/// A fae of zone level `level` (mob_tiers.yaml): its swing deals its stat 0 times 1 times its
/// stat 12 before the player's side.
fn fae_of(level: u8) -> libretrv_world::MobSeed {
    let data = libretrv_world::data::Data::builtin();
    libretrv_world::MobSeed::of_tier(
        "fae",
        data,
        level,
        libretrv_world::mobs::MobRole::Normal,
        None,
    )
}

fn step(t: &mut Harness, session: u64, at: [f32; 3]) {
    t.registry
        .move_player(
            SessionId(session),
            Position::new(at[0], at[1], at[2]),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
}

/// Every player sees everyone: no hidden player (trvd hides its hidden puppets from clients).
fn everyone(_: EntityId) -> bool {
    true
}

#[test]
fn swings_kill_and_remove_mob() {
    // A Novice kill's experience, slowed (tuning.yaml's xp).
    let kill = tuning().xp.slowed(f64::from(tuning().xp.kill[0]));
    let combat = tuning().combat.clone();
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
            None,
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
            .strike(SessionId(1), strike.clone(), None, now, &everyone)
            .unwrap();
        assert_eq!(outcome.hits, 1);
        hits += 1;
        // Both players are told the same hit, and a kill grants the killer experience and the
        // kill, and Bob near it his own.
        assert_eq!(to(&outcome.events, 1), to(&outcome.events, 2));
        let told = to(&outcome.events, 1);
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
            ..,
        ] = told[..]
        else {
            panic!("one hit on the mob: {:?}", outcome.events);
        };
        assert_eq!(
            (hit, attacker, kind),
            (mob, EntityId(1), HitKind::of(&strike))
        );
        if died {
            let gained = |player, kills| WorldEvent::ExperienceGained {
                player,
                class: t.hub().player(SessionId(1)).unwrap().class,
                amount: kill,
                progress: Progress::at(1, kill),
                levels: 0,
                kills,
            };
            assert_eq!(told[1..], [gained(EntityId(1), 1), gained(EntityId(2), 0)]);
            assert_eq!(
                t.registry
                    .player_progress(SessionId(1))
                    .unwrap()
                    .into_values()
                    .collect::<Vec<_>>(),
                [Progress::at(1, kill)]
            );
        } else {
            assert_eq!(told.len(), 1);
        }
        let factor = if kind == HitKind::Ability {
            combat.ability_factor
        } else {
            1.0
        };
        let base = combat.player_damage * factor;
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
    // A dead mob takes no more hits and goes away remove_after_death after the blow.
    let after = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &everyone)
        .unwrap();
    assert_eq!(after.hits, 0);
    let removal = combat.remove_after_death;
    assert!(t.registry.tick(now + removal / 2).is_empty());
    assert_eq!(t.hub().mob_count(), 1, "dead, not yet gone");
    let gone = t.registry.tick(now + removal);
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
            None,
            now,
            &everyone,
        )
        .unwrap();
    assert_eq!(far.hits, 0);
    assert!(t.hub().mob(other).is_some());
}

#[test]
fn strike_removes_mobs_by_id() {
    let mut t = Harness::new();
    let (bob, alice) = (t.account("Bob"), t.account("Alice"));
    // Bob joins first, as session 3: the session order is not the join order.
    t.join(3, bob);
    t.join(1, alice);
    let now = Instant::now();
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), mob("fae", HEALTH), 3, now)
        .unwrap();
    let mobs: Vec<EntityId> = spawned.mobs.iter().map(|view| view.entity).collect();
    assert!(mobs.is_sorted());
    // One blow kills the three within her ability's reach, so they go in one tick.
    let blow = flat_hit(1_000_000);
    let struck = t
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &everyone)
        .unwrap();
    let gone = t.registry.tick(now + tuning().combat.remove_after_death);
    let mut told = Vec::new();
    for events in [&spawned.events, &struck.events, &gone] {
        told.extend(events.iter().filter_map(|out| match out.event {
            WorldEvent::MobSpawned(ref view) => Some((out.to.0, "born", view.entity)),
            WorldEvent::MobHit { mob, .. } => Some((out.to.0, "hit", mob)),
            WorldEvent::MobRemoved { mob, .. } => Some((out.to.0, "gone", mob)),
            _ => None,
        }));
    }
    // Their births, hits and removals each in id order, each to session 1, then to session 3.
    let each = |what| {
        mobs.iter()
            .flat_map(move |&mob| [(1, what, mob), (3, what, mob)])
    };
    let wanted: Vec<_> = ["born", "hit", "gone"].into_iter().flat_map(each).collect();
    assert_eq!(told, wanted);
}

#[test]
fn pvp_players_kill_and_respawn() {
    let combat = tuning().combat.clone();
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
    // Alice does not see Carol (trvd: a hidden puppet), so Carol is never her target.
    let unseen = |entity: EntityId| entity != EntityId(3);
    // PvE: an ability within reach of Bob does nothing to him.
    let pve = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &unseen)
        .unwrap();
    assert_eq!((pve.hits, pve.events.len()), (0, 0));

    // PvP on: the ability, which trvd knows no damage of, costs Bob ability_factor times
    // player_damage. Alice's base stats add no physical damage, nor a chance of a critical or a
    // double hit. Every player of the world is told.
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &unseen)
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
            ..
        },
    ] = to(&hit.events, 3)[..]
    else {
        panic!("one hurt player: {:?}", hit.events);
    };
    assert_eq!(
        (victim, attacker, kind, critical),
        (EntityId(2), EntityId(1), HitKind::Ability, false)
    );
    assert_eq!(amount, combat.player_damage * combat.ability_factor);
    assert_eq!(health_after, 1000.0 - amount);
    let bob_health = t.registry.player_health(SessionId(2)).unwrap();
    assert_eq!(bob_health.now, health_after);
    // The hit leaves his regeneration's clock as it was: it runs from his first tick.
    assert_eq!(bob_health.regen_at, None);
    // Carol stood within reach, unseen, and took nothing.
    let carol_health = t.registry.player_health(SessionId(3)).unwrap();
    assert_eq!(carol_health.now, carol_health.max);

    // More hits, each past the last one's hit window, until a death: Bob's health shows 0, and
    // every player is told he died, from Alice's side (she stands west of him).
    let mut died_at = None;
    let mut tombstone_of = None;
    for k in 1..=10 {
        let now = now + combat.hit_window * k;
        let hit = t
            .registry
            .strike(SessionId(1), Strike::Ability, None, now, &unseen)
            .unwrap();
        let told = to(&hit.events, 2);
        if let [
            WorldEvent::PlayerHurt { health_after, .. },
            WorldEvent::PlayerDied {
                victim,
                killer,
                away,
                raised,
                tombstone,
            },
        ] = told[..]
        {
            assert_eq!(health_after, 0.0);
            assert_eq!(
                (victim, killer, away, raised),
                (EntityId(2), EntityId(1), [1.0, 0.0, 0.0], false)
            );
            // He leaves a tombstone where he fell, facing his way.
            let stone = tombstone.expect("a tombstone");
            assert_eq!(stone.position, [spawn.x + 2.0, spawn.y, spawn.z]);
            assert_eq!(stone.yaw, 0.0);
            tombstone_of = Some(stone);
            assert_eq!(to(&hit.events, 1), told);
            assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 0.0);
            assert!(t.registry.is_dead(SessionId(2)));
            died_at = Some(now);
            break;
        }
    }
    let died_at = died_at.expect("no death within ten hits");
    // Dead, Bob is out of the fight: Alice's hits pass him and his own strike does nothing.
    let passed = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &unseen)
        .unwrap();
    assert_eq!(passed.hits, 0);
    let his = t
        .registry
        .strike(SessionId(2), Strike::Ability, None, now, &everyone)
        .unwrap();
    assert_eq!((his.hits, his.events.len()), (0, 0));
    assert_eq!(
        t.registry.respawn(SessionId(1), now),
        Err(RespawnRefusal::Alive)
    );
    assert_eq!(
        t.registry.respawn(SessionId(9), now),
        Err(RespawnRefusal::NotInWorld)
    );
    // His gate stays open, as the PC server's (respawn_delay_ms 0), and he asks at once: before a
    // tick past his death ended what he held, so his respawn waits for that tick's end. The tick
    // tells nothing of the gate.
    assert_eq!(combat.respawn_delay, Duration::ZERO);
    assert_eq!(t.registry.respawn(SessionId(2), now), Ok(Vec::new()));
    assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 0.0);
    let ticked = t.registry.tick(died_at + TICK);
    assert!(!ticked.iter().any(|o| matches!(
        o.event,
        WorldEvent::RespawnAllowed { .. } | WorldEvent::RespawnHeld { .. }
    )));
    // He respawns at the spawn, whole, and every player is told; his tombstone goes with it, the
    // others told so.
    let stone = tombstone_of.unwrap();
    let back: Vec<_> = (ticked.into_iter())
        .filter(|o| {
            matches!(
                o.event,
                WorldEvent::PlayerRespawned { .. } | WorldEvent::TombstoneGone { .. }
            )
        })
        .collect();
    assert_eq!(recipients(&back).into_iter().collect::<Vec<_>>(), [1, 2, 3]);
    let respawned = WorldEvent::PlayerRespawned {
        entity: EntityId(2),
        health: 1000.0,
        spawn,
        raised: false,
        tombstone: Some(stone),
    };
    assert_eq!(to(&back, 2), std::slice::from_ref(&respawned));
    let gone = WorldEvent::TombstoneGone {
        tombstone: stone.entity,
        position: stone.position,
    };
    for session in [1, 3] {
        assert_eq!(to(&back, session), [respawned.clone(), gone.clone()]);
    }
    assert!(!t.registry.is_dead(SessionId(2)));
    let health = t.registry.player_health(SessionId(2)).unwrap();
    assert_eq!((health.now, health.regen_at), (1000.0, None));
    assert_eq!(
        t.registry.respawn(SessionId(2), died_at + TICK),
        Err(RespawnRefusal::Alive)
    );

    // Switched off, hits stop.
    t.registry
        .set_pvp(&mut t.store, server(), hub, false, None)
        .unwrap();
    let off = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &unseen)
        .unwrap();
    assert_eq!(off.hits, 0);
}

#[test]
fn mob_hits_cost_regenerating_health() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    // trvd's base stats (tuning.yaml's), whose HealthRegen of 25 regenerates.
    let base = libretrv_world::data::Data::builtin().player_base_stats();
    let seed = PlayerSeed::new(alice).with_base_stats(base);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    let start = Instant::now();
    // A fae of zone level 2: its swing is its stat 0 times 1 times its stat 12 (12 * 1 * 5.52,
    // whole), then her side (her incoming factor 1, no Light or Dark): 66 a hit.
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), fae_of(2), 1, start)
        .unwrap();
    let (mob, at) = (spawned.mobs[0].entity, spawned.mobs[0].position);
    step(&mut t, 1, [at[0] - 1.0, at[1], at[2]]);
    // Three seconds next to it: it swings, and each hit costs 66 (the health comes back a little
    // between two swings).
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
                ..
            } = event
            {
                assert_eq!((victim, attacker, kind), (EntityId(1), mob, HitKind::Mob));
                assert!(!critical);
                assert_eq!(amount, 66.0);
                healths.push(health_after);
            }
        }
    }
    assert!(healths.len() >= 2, "{healths:?}");
    assert_eq!(healths[0], 934.0);
    assert!(healths.windows(2).all(|pair| pair[1] < pair[0]));
    // Far away, health comes back at the client's 7.5 a second (0.1 * HealthRegen 25 + 0.005 *
    // 1,000), told every regen_period, up to the maximum, then rests.
    step(&mut t, 1, [at[0] + 200.0, at[1], at[2]]);
    let mut regen = Vec::new();
    let until = now + tuning().combat.regen_period * 60;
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
    // Full once, then it rests.
    assert_eq!(regen.iter().filter(|health| **health == 1000.0).count(), 1);
    assert_eq!(t.registry.player_health(SessionId(1)).unwrap().now, 1000.0);
}

#[test]
fn damaged_blocks_regrow_unless_they_go() {
    let regrow = tuning().wear.regrow_after;
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let hub = t.hub;
    let start = Instant::now();
    // Stone of 1,200, 100 a hit, as trvd works the hits out.
    let stone = BlockPos::new(40, SURFACE - 1, 40);
    assert_eq!(t.registry.wear_block(hub, stone, 1200, 100, start), 100);
    // Another hit 3 s later, then 5 s of quiet: the damage, under a fifth of the stone's 1,200,
    // heals in one step, to both.
    let later = start + Duration::from_secs(3);
    assert_eq!(t.registry.wear_block(hub, stone, 1200, 100, later), 100);
    assert_eq!(t.hub().block_wear(stone), 200);
    assert!(
        t.registry.tick(start + regrow).is_empty(),
        "five seconds after the first hit is not five after the last"
    );
    let regrown = t.registry.tick(later + regrow);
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
    assert!(t.registry.tick(later + regrow * 2).is_empty());
    // The hit is at most what the block has left, and a world not loaded wears nothing.
    let grass = BlockPos::new(41, SURFACE, 40);
    assert_eq!(t.registry.wear_block(hub, grass, 50, 100, later), 50);
    assert_eq!(t.registry.wear_block(hub, grass, 50, 100, later), 0);
    assert_eq!(
        t.registry.wear_block(WorldId(404), grass, 50, 100, later),
        0
    );
}

#[test]
fn mobs_kill_player_leaving_tombstone() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    // Five fae of zone level 3 (90 a hit) around her swing until she dies: the last hit shows 0
    // and her death follows it.
    // They are born 0.4 s apart, so that their swings do not all fall in her 0.3 s hit window.
    let mut mobs: Vec<EntityId> = Vec::new();
    let mut now = start;
    let mut death = None;
    while now < start + Duration::from_secs(60) && death.is_none() {
        if mobs.len() < 5 && now >= start + Duration::from_millis(400) * mobs.len() as u32 {
            let fae = (t.registry).spawn_mobs(SessionId(1), fae_of(3), 1, now);
            mobs.push(fae.unwrap().mobs[0].entity);
        }
        now += TICK;
        let told = to(&t.registry.tick(now), 1);
        for (at, event) in told.iter().enumerate() {
            if let WorldEvent::PlayerDied {
                victim,
                killer,
                tombstone,
                ..
            } = event
            {
                assert_eq!(*victim, EntityId(1));
                assert!(mobs.contains(killer), "{killer:?}");
                assert!(matches!(
                    told[at - 1],
                    WorldEvent::PlayerHurt {
                        health_after: 0.0,
                        ..
                    }
                ));
                death = Some((now, tombstone.expect("a tombstone")));
            }
        }
    }
    let (died, stone) = death.expect("no death within a minute");
    assert!(t.registry.is_dead(SessionId(1)));
    let feet = t.hub().player(SessionId(1)).unwrap().position.to_array();
    assert_eq!(stone.position, feet, "where she fell");
    // Dead, she is out of their sight: every chase ends, no swing lands, nothing heals her, and
    // her gate is never told shut.
    let mut gave_up = std::collections::BTreeSet::new();
    while now < died + Duration::from_secs(3) {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::PlayerHurt { .. } => panic!("a hit on the dead"),
                WorldEvent::HealthRegenerated { .. } => panic!("the dead healed"),
                WorldEvent::RespawnHeld { .. } => panic!("a held respawn"),
                WorldEvent::MobState {
                    mob,
                    state: libretrv_world::MobState::GiveUp,
                } => {
                    gave_up.insert(mob);
                }
                _ => {}
            }
        }
    }
    assert_eq!(gave_up.len(), mobs.len(), "{gave_up:?}");
    // She respawns whole, her tombstone with it.
    let back = t.registry.respawn(SessionId(1), now).unwrap();
    assert!(matches!(
        to(&back, 1)[..],
        [WorldEvent::PlayerRespawned { health: 1000.0, tombstone: Some(gone), .. }] if gone == stone
    ));
}

/// A player's hit that a mob lives through knocks it back by the hit's f10 (`FUN_1408bfb90`):
/// it flies off away from her and up, told after the hit, and lands further off.
#[test]
fn player_hit_knocks_mob_back() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let now = Instant::now();
    let (mob, at) = fae_beside(&mut t, now);
    step(&mut t, 1, [at[0] - 1.5, at[1], at[2]]);
    let blow = DamageInfo {
        knockback_factor: 1.0,
        ..flat_hit(100)
    };
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &everyone)
        .unwrap();
    let told = to(&hit.events, 1);
    let knocked = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobKnocked { .. }));
    let hit_at = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { .. }));
    let (Some(knocked), Some(hit_at)) = (knocked, hit_at) else {
        panic!("{told:?}");
    };
    assert!(hit_at < knocked, "{told:?}");
    let WorldEvent::MobKnocked {
        mob: pushed,
        velocity,
    } = told[knocked]
    else {
        unreachable!();
    };
    // 100 of 1,100 is a share of 1.36 (15 * 100 / 1,100), within 0.75 and 1.25 at 1.25. That's
    // 5 * 1.25 less its stability's share along +x, away from her, and up 5 * 0.33 * that.
    assert_eq!(pushed, mob);
    assert!(velocity[0] > 5.0 && velocity[0] <= 6.25, "{velocity:?}");
    assert!(
        (velocity[1] - 0.33 * velocity[0]).abs() < 1e-3,
        "{velocity:?}"
    );
    assert_eq!(velocity[2], 0.0);
    // It flies off, further from her than it stood, before it comes back at her.
    let mut told = Vec::new();
    for k in 1..=40 {
        for event in to(&t.registry.tick(now + TICK * k), 1) {
            if let WorldEvent::MobMoved {
                mob: moved,
                position,
                ..
            }
            | WorldEvent::MobPosition {
                mob: moved,
                position,
                ..
            }
            | WorldEvent::MobPlaced {
                mob: moved,
                position,
            } = event
                && moved == mob
            {
                told.push((k, position));
            }
        }
    }
    let furthest = told.iter().map(|(_, at)| at[0]).fold(f32::MIN, f32::max);
    assert!(furthest > at[0] + 0.5, "{told:?} from {at:?}");
}

#[test]
fn pvp_spares_loading_player() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(2),
            PlayerSeed::new(bob).with_loading(true),
        )
        .unwrap();
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    let now = Instant::now();
    let strike = |t: &mut Harness, now| {
        t.registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap()
            .hits
    };
    // Behind his loading screen, Bob is no target.
    assert_eq!(strike(&mut t, now), 0);
    assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 1000.0);
    // Loaded, he is.
    assert!(t.registry.client_loaded(SessionId(2)).unwrap());
    assert_eq!(strike(&mut t, now + tuning().combat.hit_window), 1);
}

#[test]
fn deaths_off_hit_knocks_out() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    t.registry.set_player_death(false);
    let start = Instant::now();
    for k in 0..12 {
        // Each past the last one's hit window.
        let now = start + tuning().combat.hit_window * k;
        let hit = t
            .registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap();
        if let [
            WorldEvent::PlayerHurt { health_after, .. },
            WorldEvent::Knockout {
                victim,
                health,
                spawn: back,
            },
        ] = to(&hit.events, 2)[..]
        {
            // The hit shows 1, he is whole again and goes to the spawn; nobody died.
            assert_eq!(health_after, 1.0);
            assert_eq!((victim, health, back), (EntityId(2), 1000.0, spawn));
            assert!(!t.registry.is_dead(SessionId(2)));
            assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 1000.0);
            return;
        }
    }
    panic!("no knockout within twelve hits");
}

#[test]
fn lethal_hit_saved_or_kills() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    // Its health after, what is told, whether it died and when it was saved, of a blow at `ms`.
    let blow = |t: &mut Harness, flat, ms| {
        let info = flat_hit(flat);
        let hit = t
            .registry
            .strike(
                SessionId(1),
                Strike::Ability,
                Some(&info),
                at(ms),
                &everyone,
            )
            .unwrap();
        match to(&hit.events, 2)[0] {
            WorldEvent::PlayerHurt {
                health_after,
                amount,
                saved,
                ..
            } => (health_after, amount, saved),
            ref other => panic!("{other:?}"),
        }
    };
    let (lethal, saved) = (1_000_000, |ms| (1.0, 1e6, Some(at(ms))));
    let killed = (0.0, 1.0, None);
    // From full health a far greater blow is saved, told whole, and he lives at 1.
    assert_eq!(blow(&mut t, lethal, 0), saved(0));
    assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 1.0);
    // Under half, inside 10 s of it, the next kills him.
    assert_eq!(blow(&mut t, lethal, 1_000), killed);
    assert!(t.registry.is_dead(SessionId(2)));
    // That forgot the save: back and under half, he is saved inside the first's 10 s, once the
    // hit window of the blow that took him under half has passed. A tick past his death ends what
    // he held first: a respawn asked before it waits for it.
    t.registry.tick(at(1_050));
    t.registry.respawn(SessionId(2), at(5_000)).unwrap();
    blow(&mut t, 600, 5_000);
    assert_eq!(blow(&mut t, lethal, 5_300), saved(5_300));
    // 10 s on he is saved again, and just short of the next 10 s he is not.
    assert_eq!(blow(&mut t, lethal, 15_300), saved(15_300));
    assert_eq!(blow(&mut t, lethal, 25_299), killed);
}

#[test]
fn fractional_health_saved_or_kills() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    // Alice never hits critically or twice; Bob's most is half a point over a whole number.
    let mut sure = PlayerSeed::new(alice);
    sure.base_stats[CRITICAL_HIT_CHANCE] = 0.0;
    sure.base_stats[DOUBLE_HIT_CHANCE] = 0.0;
    t.registry
        .join_hub(&mut t.store, SessionId(1), sure)
        .unwrap();
    let bob_seed = PlayerSeed::new(bob).with_max_health(1_000.5);
    t.registry
        .join_hub(&mut t.store, SessionId(2), bob_seed)
        .unwrap();
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    // A blow of 1,000 leaves him half a point: below 1, so it is saved, and the next kills him.
    let blow = flat_hit(1_000);
    let now = Instant::now();
    t.registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &everyone)
        .unwrap();
    assert!(!t.registry.is_dead(SessionId(2)));
    let later = now + tuning().combat.hit_window;
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), later, &everyone)
        .unwrap();
    let killed = matches!(
        to(&hit.events, 2)[..],
        [
            WorldEvent::PlayerHurt {
                health_after,
                ..
            },
            WorldEvent::PlayerDied { .. },
        ] if health_after == 0.0
    );
    assert!(killed, "the blow did not kill Bob");
    assert!(t.registry.is_dead(SessionId(2)));
}

/// Alice's full revive channel on Bob's tombstone raises him where he fell, his tombstone gone,
/// and counts her `Revives` and his `Revived`; from beyond the reach, or on no tombstone (Bob's
/// own entity among them), nothing.
#[test]
fn revive_raises_tombstone_player() {
    let combat = tuning().combat.clone();
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    let saved = Instant::now();
    let died = saved + combat.hit_window;
    let mut stone = None;
    for at in [saved, died] {
        let lethal = flat_hit(1_000_000);
        let hit = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&lethal), at, &everyone);
        for event in to(&hit.unwrap().events, 1) {
            if let WorldEvent::PlayerDied { tombstone, .. } = event {
                stone = tombstone;
            }
        }
    }
    let stone = stone.expect("a tombstone");
    let now = died + TICK;
    t.registry.tick(now);
    // From 10 blocks off, or on another entity, the dead one's own too, nothing.
    step(&mut t, 1, [stone.position[0] + 10.0, spawn.y, spawn.z]);
    assert!(
        t.registry
            .revive(SessionId(1), stone.entity, now)
            .is_empty()
    );
    step(&mut t, 1, [stone.position[0] + 1.0, spawn.y, spawn.z]);
    for other in [EntityId(1), EntityId(2)] {
        assert!(t.registry.revive(SessionId(1), other, now).is_empty());
    }
    assert!(t.registry.is_dead(SessionId(2)));
    let raised = t.registry.revive(SessionId(1), stone.entity, now);
    assert!(!t.registry.is_dead(SessionId(2)));
    let metric =
        |name| libretrv_content::tables::player_metric(name).and_then(|m| usize::try_from(m).ok());
    let told = to(&raised, 2);
    assert!(
        told.iter()
            .any(|event| matches!(event, WorldEvent::PlayerRespawned {
            raised: true, tombstone: Some(gone), spawn: at, ..
        } if *gone == stone && at.to_array() == stone.position)),
        "{told:?}"
    );
    let revived = WorldEvent::MetricAdded {
        player: EntityId(2),
        metric: metric("Revived").unwrap(),
        amount: 1,
    };
    assert!(told.contains(&revived), "{told:?}");
    let revives = WorldEvent::MetricAdded {
        player: EntityId(1),
        metric: metric("Revives").unwrap(),
        amount: 1,
    };
    assert!(to(&raised, 1).contains(&revives));
}

#[test]
fn dead_transfer_arrives_dead() {
    let combat = tuning().combat.clone();
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let spawn = t.hub().spawn();
    step(&mut t, 2, [spawn.x + 2.0, spawn.y, spawn.z]);
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, server(), hub, true, None)
        .unwrap();
    let max = t.registry.player_health(SessionId(2)).unwrap().max;
    // Alice's second lethal hit, past the first's hit window, kills Bob, her first being saved.
    let saved = Instant::now();
    let died = saved + combat.hit_window;
    let lethal = flat_hit(1_000_000);
    let mut stone = None;
    for at in [saved, died] {
        let hit = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&lethal), at, &everyone)
            .unwrap();
        for event in to(&hit.events, 1) {
            if let WorldEvent::PlayerDied { tombstone, .. } = event {
                stone = tombstone;
            }
        }
    }
    assert!(t.registry.is_dead(SessionId(2)));
    let stone = stone.expect("a tombstone");

    // He arrives in an adventure world dead, at 0 health; Alice sees his tombstone go with him.
    let adventure = t
        .registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
        .unwrap()
        .id;
    let decision = t
        .registry
        .request_world_change(&mut t.store, SessionId(2), &WorldTarget::Id(adventure))
        .unwrap();
    let moved = t.registry.transfer(&mut t.store, &decision).unwrap();
    let gone = WorldEvent::TombstoneGone {
        tombstone: stone.entity,
        position: stone.position,
    };
    let departure = &moved.departure.events;
    assert!(to(departure, 1).contains(&gone), "{departure:?}");
    let entity = joined_entity(&moved.events, 2);
    assert!(t.registry.is_dead(SessionId(2)));
    assert_eq!(t.registry.player_health(SessionId(2)).unwrap().now, 0.0);

    // Nothing heals him there, and he may respawn, whole, with no tombstone to take.
    let early = t.registry.tick(died + combat.regen_period * 2);
    assert!(!early.iter().any(|o| match o.event {
        WorldEvent::HealthRegenerated { entity: healed, .. } => healed == entity,
        _ => false,
    }));
    let back = t
        .registry
        .respawn(SessionId(2), died + combat.regen_period * 2)
        .unwrap();
    assert!(matches!(
        to(&back, 2)[..],
        [
            WorldEvent::PlayerRespawned {
                tombstone: None,
                ..
            },
            ..
        ]
    ));
    assert_eq!(
        t.registry.player_health(SessionId(2)),
        Some(Health::full(max))
    );
}

/// Who comes after a death is shown its tombstone once, and told when it goes.
#[test]
fn newcomers_are_shown_tombstones() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    let now = Instant::now();
    let died = t.registry.kill_player(SessionId(1), now).unwrap();
    let stone = died.iter().find_map(|o| match o.event {
        WorldEvent::PlayerDied { tombstone, .. } => tombstone,
        _ => None,
    });
    let stone = stone.expect("a tombstone");
    assert!(t.registry.show_tombstones(SessionId(1)).unwrap().is_empty());
    t.join(2, bob);
    let shown = t.registry.show_tombstones(SessionId(2)).unwrap();
    let [
        WorldEvent::TombstoneShown {
            victim, tombstone, ..
        },
    ] = to(&shown, 2)[..]
    else {
        panic!("one tombstone: {shown:?}");
    };
    assert_eq!((victim, tombstone), (EntityId(1), stone));
    assert!(t.registry.show_tombstones(SessionId(2)).unwrap().is_empty());
    t.registry.respawn(SessionId(1), now).unwrap();
    let back = t.registry.tick(now + TICK);
    let gone = |event: &WorldEvent| matches!(event, WorldEvent::TombstoneGone { .. });
    assert!(to(&back, 2).iter().any(gone));
}

#[test]
fn kill_levels_up_class() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    // Alice and Bob join with their class a Novice kill short of level 4 (120 takes level 3 to
    // 4); Bob stands near the kill and shares its experience.
    let kill = tuning().xp.slowed(f64::from(tuning().xp.kill[0]));
    let class = t.registry.content().classes.iter().next().unwrap().id;
    for (session, account) in [(1, alice), (2, bob)] {
        let seed = libretrv_world::PlayerSeed::new(account)
            .with_progress([(class, Progress::at(3, 120 - kill))].into_iter().collect());
        t.registry
            .join_hub(&mut t.store, SessionId(session), seed)
            .unwrap();
        t.registry
            .switch_class(&mut t.store, SessionId(session), class)
            .unwrap();
    }
    let now = Instant::now();
    let (_, at) = fae_beside(&mut t, now);
    step(&mut t, 1, [at[0] - 1.0, at[1], at[2]]);
    for _ in 0..10 {
        let outcome = t
            .registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap();
        if let Some(gained) = to(&outcome.events, 1)
            .into_iter()
            .find(|event| matches!(event, WorldEvent::ExperienceGained { .. }))
        {
            assert_eq!(
                gained,
                WorldEvent::ExperienceGained {
                    player: EntityId(1),
                    class,
                    amount: kill,
                    progress: Progress::at(4, 0),
                    levels: 1,
                    kills: 1,
                }
            );
            // Each level up, Bob's from Alice's strike too, adds its class records and power
            // rank: 15 a level, 60 at level 4.
            for session in [1, 2] {
                let player = EntityId(session);
                let told = to(&outcome.events, session);
                assert!(told.iter().any(|event| matches!(
                    event,
                    WorldEvent::StatsChanged { player: changed, change }
                        if *changed == player && change.removed.len() == 1
                )));
                let ranked = WorldEvent::PowerRankChanged {
                    player,
                    power_rank: 60,
                };
                assert!(told.contains(&ranked), "{session}'s power rank");
                assert_eq!(t.registry.power_rank(SessionId(session)), Some(60));
            }
            return;
        }
    }
    panic!("no kill within ten abilities");
}

#[test]
fn firefly_bullet_keeps_timings() {
    use libretrv_world::ability_entities::sweep::Capsule;
    use libretrv_world::mobs::firefly_shooter;
    use libretrv_world::{MOB_TEAM, MobAttack};

    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let mut firefly = mob("firefly", HEALTH).with_attack(MobAttack::Ranged(firefly_attack()));
    // All but sure of a double (or critical) hit, were its bullet's hit to roll dice; level 0's
    // physical damage, 6.
    let base = libretrv_world::mobs::base_stats();
    let sure = |stat| match stat {
        CRITICAL_HIT_CHANCE | DOUBLE_HIT_CHANCE => 999.0,
        libretrv_world::combat::PHYSICAL_DAMAGE => 6.0,
        _ => base.stat(stat),
    };
    firefly.stats = libretrv_world::combat::CombatStats::from_values(std::array::from_fn(sure));
    let spawned = t.registry.spawn_mobs(SessionId(1), firefly, 1, start);
    let view = spawned.unwrap().mobs[0].clone();
    let (mob, mut faces) = (view.entity, view.yaw);
    let instance = t.registry.instance(t.hub).unwrap();
    let (her, feet) = {
        let player = instance.player(SessionId(1)).unwrap();
        (player.entity, player.position.to_array())
    };
    let (ranged, shooter) = (firefly_attack(), firefly_shooter());
    // Beside her it shoots twice; each bullet leaves it, hits her, is told its last velocity in
    // the hit's tick and goes the tick after.
    let mut now = start;
    let (mut shots, mut bullets, mut hits) = (Vec::new(), Vec::new(), Vec::new());
    let (mut stops, mut gone) = (Vec::new(), Vec::new());
    while now < start + Duration::from_secs(10) && gone.len() < 2 {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobAttack { mob: by, .. } if by == mob => shots.push(now),
                WorldEvent::MobMoved { mob: by, yaw, .. }
                | WorldEvent::MobTurned { mob: by, yaw }
                    if by == mob =>
                {
                    faces = yaw;
                }
                WorldEvent::BulletFired {
                    bullet,
                    owner,
                    team,
                    draw,
                    prefab,
                    origin,
                    velocity,
                    yaw,
                    life,
                    ..
                } if owner == mob => {
                    assert_eq!((team, &prefab), (MOB_TEAM, &shooter.bullets[0]));
                    assert_eq!(yaw, faces, "it faces the way its mob was last told to");
                    assert_eq!(life, Duration::from_secs_f32(shooter.life));
                    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
                    assert!((speed - ranged.speed).abs() < 1e-3, "{speed}");
                    bullets.push((bullet, draw, origin, velocity, now));
                }
                WorldEvent::PlayerHurt {
                    victim,
                    attacker,
                    kind,
                    amount,
                    critical,
                    ..
                } if attacker == mob => {
                    assert_eq!((victim, kind, critical), (her, HitKind::Mob, false));
                    // Its stat 0 times 1 times its stat 12 (1), then her side: 6, no share.
                    assert_eq!(amount, 6.0, "not the swing's formula");
                    hits.push(now);
                }
                WorldEvent::BulletStopped { bullet, velocity } => {
                    stops.push((bullet, velocity, now))
                }
                WorldEvent::AbilityEntityGone { entity, position } => {
                    gone.push((entity, position, now));
                }
                _ => {}
            }
        }
    }
    assert_eq!(gone.len(), 2, "two bullets gone within 10 s");
    assert_eq!(hits.len(), 2, "one hit a bullet: it rolls no dice");
    assert_eq!(shots[1] - shots[0], ranged.period, "its shots' period");
    assert_ne!(bullets[0].1, bullets[1].1, "a number of each bullet's own");
    // One id a shot, the next after the firefly's own.
    let ids = [bullets[0].0, bullets[1].0];
    assert_eq!(ids, [view.ability.0 + 1, view.ability.0 + 2].map(EntityId));
    let tick = TICK.as_secs_f32();
    for k in 0..2 {
        let (bullet, _, origin, velocity, fired) = bullets[k];
        // At the first tick its wind-up after its shot.
        let waited = fired - shots[k];
        assert!(
            waited >= ranged.wind_up && waited < ranged.wind_up + TICK,
            "{waited:?}"
        );
        // She stands within its sweep at its birth: hit in its shot's tick.
        assert_eq!(hits[k], fired, "its hit in its shot's tick");
        let (stopped, last, told) = stops[k];
        assert_eq!(
            (stopped, told),
            (bullet, hits[k]),
            "its stop in its hit's tick"
        );
        let (entity, rest, went) = gone[k];
        assert_eq!(
            (entity, went),
            (bullet, told + TICK),
            "gone the tick after its stop"
        );
        // It rests on her body, 0.001 off its surface.
        let gap = Capsule::PLAYER.gap(feet, rest);
        assert!(gap.abs() <= 0.001 + 1e-3, "{gap} off her body");
        // Its last velocity: along its way, at what takes it from where it is to its rest in a
        // tick, at most its speed.
        let flown = (told - fired).as_secs_f32();
        let way: Vec<f32> = velocity.iter().map(|v| v / ranged.speed).collect();
        let left: f32 = (0..3)
            .map(|i| (rest[i] - origin[i] - velocity[i] * flown) * way[i])
            .sum();
        let speed = (left / tick).clamp(0.0, ranged.speed);
        let off = (0..3)
            .map(|i| (last[i] - way[i] * speed).powi(2))
            .sum::<f32>()
            .sqrt();
        assert!(off < 1e-2, "{last:?}, not {speed} along its way");
    }
}

#[test]
fn mobs_ignore_loading_player() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            libretrv_world::PlayerSeed::new(alice).with_loading(true),
        )
        .unwrap();
    let start = Instant::now();
    let (_, at) = fae_beside(&mut t, start);
    step(&mut t, 1, [at[0] - 1.0, at[1], at[2]]);
    let hurt = |events: Vec<WorldEvent>| {
        events
            .iter()
            .filter(|event| matches!(event, WorldEvent::PlayerHurt { .. }))
            .count()
    };
    // Three seconds beside the mob while the loading screen is up: not one hit.
    let mut now = start;
    let mut hits = 0;
    while now < start + Duration::from_secs(3) {
        now += TICK;
        hits += hurt(to(&t.registry.tick(now), 1));
    }
    assert_eq!(hits, 0);
    assert_eq!(t.registry.player_health(SessionId(1)).unwrap().now, 1000.0);
    // Loaded, it is in the fight; said once.
    assert!(t.registry.client_loaded(SessionId(1)).unwrap());
    assert!(!t.registry.client_loaded(SessionId(1)).unwrap());
    let until = now + Duration::from_secs(3);
    while now < until {
        now += TICK;
        hits += hurt(to(&t.registry.tick(now), 1));
    }
    assert!(hits >= 1, "{hits}");
}

/// Each install class swing on a bone sweeps its bone's path within its reach; prints counts only.
#[test]
fn class_swings_sweep_bone_paths() {
    use libretrv_content::tables::{BlockAttacks, Swings};
    use libretrv_world::combat::{MeleeReach, Sweep, TARGET_RADIUS};
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(&root).unwrap();
    let swings = Swings::load(&install).unwrap();
    let (uses, prefabs) =
        libretrv_content::tables::AbilityUses::load(&install, &Default::default(), Vec::new())
            .unwrap();
    let attacks = BlockAttacks::of(&prefabs, uses.bar());
    let at = [0.0, 50.0, 0.0];
    let mut classes = 0;
    for (ability, paths) in swings.abilities() {
        let volume = attacks.melee(ability).expect("a melee volume");
        // A shape on the attacker itself: its swing times it, and sweeps nothing.
        if volume.bone.is_none() {
            continue;
        }
        let sweep = Sweep::of(paths).expect("a sweep");
        let reach = MeleeReach::of(volume).with_sweep(Some(Arc::new(sweep.clone())));
        let radius = reach.radius();
        let (low, high) = reach.heights();
        eprintln!(
            "{ability}: {} variant(s), {} anchors, reach {radius:.2}, heights {low:.2} to {high:.2}",
            paths.len(),
            sweep.anchors().len()
        );
        assert!((1.5..7.0).contains(&radius), "{ability}: {radius}");
        // Facing +z: what stands 1.5 ahead is hit by every class's swing; what stands past
        // the reach, in any direction, is not.
        assert!(
            reach.reaches(at, Some(0.0), [0.0, 50.0, 1.5], TARGET_RADIUS, 2.5),
            "{ability}: 1.5 ahead"
        );
        for deg in (0..360).step_by(15) {
            let r = (deg as f32).to_radians();
            let far = radius + 0.05;
            let target = [far * r.sin(), 50.0, far * r.cos()];
            assert!(
                !reach.reaches(at, Some(0.0), target, TARGET_RADIUS, 2.5),
                "{ability} at {deg}°"
            );
        }
        classes += 1;
    }
    eprintln!(
        "{classes} class abilities sweep; skipped {:?}",
        swings.skipped
    );
    assert!(classes >= 7, "{classes}");
    // The knight's two swings sweep both sides in front of it.
    let knight = swings.get("abilities/knight/basic_melee");
    let reach = MeleeReach::of(attacks.melee("abilities/knight/basic_melee").unwrap())
        .with_sweep(Sweep::of(knight).map(Arc::new));
    for deg in [-60.0f32, -30.0, 0.0, 30.0, 60.0] {
        let r = deg.to_radians();
        let target = [2.5 * r.sin(), 50.0, 2.5 * r.cos()];
        assert!(
            reach.reaches(at, Some(0.0), target, TARGET_RADIUS, 2.5),
            "knight at {deg}°"
        );
    }
}

/// A swing fills its swinger's fuel by each mob it hits, and a shot empties it after its bullet.
#[test]
fn swing_fills_fuel_per_mob() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, FuelDef, FuelDefs, FuelMode, MeleeShape, Prefab, Prefabs,
        Projectile, Shooter, UseKind,
    };
    use libretrv_world::combat::MeleeReach;
    use libretrv_world::{Outgoing, abilities::AbilityInput, ability_entities::ShotHit};
    // A throw whose shot spends all of type 2, defined as the install's shuriken.
    let star = Prefab {
        path: "abilities/test/star".into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile::default())),
        gravity: Some(0.0),
        ..Prefab::default()
    };
    let throw = AbilityUse {
        path: "abilities/test/throw".into(),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![star.path.clone()],
            fuel_type: 2,
            fuel_amount: -1.0,
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let mut content = Arc::unwrap_or_clone(crate::common::content());
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([star]));
    content.abilities = AbilityUses::from_uses([throw]).with_readiness(&content.prefabs);
    let shuriken = FuelDef {
        max: 3.0,
        mode: FuelMode::Reset,
        rate: 10.0,
        flags: vec![1],
    };
    content.fuels = FuelDefs::from_defs([(2, shuriken)]);
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = libretrv_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::new(content), Box::new(factory));
    let mut seed = PlayerSeed::new(t.account("Alice"));
    seed.base_stats[27] = 1.0;
    let joined = t.registry.join_hub(&mut t.store, SessionId(1), seed);
    let alice = crate::common::joined_entity(&joined.unwrap(), 1);
    let bob = t.account("Bob");
    t.join(2, bob);
    let now = Instant::now();
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), mob("fae", HEALTH), 2, now)
        .unwrap();
    let [first, second] = [0, 1].map(|n| spawned.mobs[n].clone());
    let between = [0, 1, 2].map(|k| (first.position[k] + second.position[k]) / 2.0);
    step(&mut t, 1, between);
    // What Bob is told of the mobs' hits, the bullets and the pools' changes, in order.
    type Told = (&'static str, EntityId, Option<(u32, f32, f32)>);
    let told = |events: &[Outgoing]| -> Vec<Told> {
        let kept = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::MobHit { mob, .. } => Some(("hit", mob, None)),
            WorldEvent::BulletFired { bullet, .. } => Some(("bullet", bullet, None)),
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } => Some(("fuel", entity, Some((kind, old, new)))),
            _ => None,
        });
        kept.collect()
    };

    // A swing that reaches both: after each mob's hit, Alice's pool gains one.
    let reach = MeleeReach {
        shape: MeleeShape::Sphere { radius: 6.0 },
        on_bone: false,
        sweep: None,
    };
    let swing = Strike::Melee {
        yaw: None,
        reach,
        ability: false,
    };
    let blow = DamageInfo {
        flat: 1,
        damage_type: 0,
        fuel_type: 2,
        fuel_amount: 1.0,
        ..DamageInfo::DEFAULT
    };
    let struck = t
        .registry
        .strike(SessionId(1), swing, Some(&blow), now, &everyone)
        .unwrap();
    let wanted = vec![
        ("hit", first.entity, None),
        ("fuel", alice, Some((2, 0.0, 1.0))),
        ("hit", second.entity, None),
        ("fuel", alice, Some((2, 1.0, 2.0))),
    ];
    assert_eq!(told(&struck.events), wanted);
    assert_eq!(recipients(&struck.events), [1, 2].into());
    let fuel = |event: &&WorldEvent| matches!(event, WorldEvent::FuelChanged { .. });
    assert_eq!(to(&struck.events, 1).iter().filter(fuel).count(), 2);

    // At 2, a throw upwards fires its bullet, then empties the pool.
    let begin = AbilityInput::Begin {
        item: 7,
        counter: 1,
        path: "abilities/test/throw".into(),
        hit: ShotHit::Full,
    };
    let shot = AbilityInput::Shot {
        counter: 1,
        origin: [between[0], between[1] + 1.5, between[2]],
        direction: [0.0, 1.0, 0.0],
    };
    let mut events = Vec::new();
    for (ms, input) in [(100, begin), (110, shot)] {
        let at = now + Duration::from_millis(ms);
        events.extend(t.registry.ability_input(SessionId(1), input, at));
    }
    for ms in (120..=200).step_by(40) {
        events.extend(t.registry.tick(now + Duration::from_millis(ms)));
    }
    let thrown = told(&events);
    let [("bullet", _, None), ("fuel", holder, Some(emptied))] = thrown[..] else {
        panic!("a bullet, then the spend: {thrown:?}");
    };
    assert_eq!((holder, emptied), (alice, (2, 2.0, 0.0)));
}

/// A player's swing is placed at its drawn scale and meets each mob by its 0x0A capsule.
#[test]
fn swing_scaled_meets_mob_capsules() {
    use libretrv_content::tables::MeleeShape;
    use libretrv_world::ability_entities::sweep::{Body, Capsule, Shape};
    use libretrv_world::combat::{Anchor, MeleeReach, Sweep};
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let now = Instant::now();
    let anchor = Anchor {
        at: [0.0, 1.0, 2.0],
        turn: [0.0, 0.0, 0.0, 1.0],
    };
    let swing = Strike::Melee {
        yaw: Some(0.0),
        reach: MeleeReach {
            shape: MeleeShape::Lengthwise {
                radius: 0.2,
                length: 0.5,
            },
            on_bone: true,
            sweep: Sweep::new([anchor]).map(Arc::new),
        },
        ability: false,
    };
    let blow = DamageInfo {
        flat: 1,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    for (radius, [aside, ahead]) in [(0.5, [0.0, 0.6]), (1.0, [1.0, 1.2])] {
        let mut seed = mob("fae", HEALTH);
        let shape = Shape::Capsule(Capsule::of_prefab(radius, 2.0));
        seed.body = Body { shape, ..Body::MOB };
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        let (mob, at) = (spawned.mobs[0].entity, spawned.mobs[0].position);
        step(&mut t, 1, [at[0] - aside, at[1], at[2] - ahead]);
        let struck = t
            .registry
            .strike(SessionId(1), swing.clone(), Some(&blow), now, &everyone)
            .unwrap();
        let told = to(&struck.events, 1).into_iter();
        let hit = told.filter_map(|event| match event {
            WorldEvent::MobHit { mob, .. } => Some(mob),
            _ => None,
        });
        assert_eq!(hit.collect::<Vec<_>>(), [mob], "the mob of radius {radius}");
    }
}

/// A creature on the players' side whose brain is `immobile`, a delve's NPC (every `npc/delve`
/// NPC's prefab, team 1, `immobile`), takes no player's swing, ability or shot and no target. It
/// never moves, turns or attacks. A `turret` stands where it is born with no target, takes Alice,
/// turns to her and swings from where it stands. It gives up there, never stepping
/// (`FUN_14074f4a0`, `FUN_140619360`; as the delves capture shows).
#[test]
fn friendly_npc_never_fought() {
    use libretrv_world::MobState;
    use libretrv_world::mobs::{MobKind, Stance};
    type Seen = Vec<(WorldEvent, Option<[f32; 3]>)>;
    let mut t = Harness::new();
    let alice = t.account("Alice");
    let alice = joined_entity(&t.join(1, alice), 1);
    let mut now = Instant::now();
    // What the events tell of `id`, with the velocity of a motion: where it heads, its turns, its
    // states, its swings and hits.
    let about = |event: &WorldEvent, id: EntityId| match event {
        WorldEvent::MobMoved { mob, velocity, .. }
        | WorldEvent::MobSteered { mob, velocity, .. }
        | WorldEvent::MobPosition { mob, velocity, .. }
        | WorldEvent::MobVelocity { mob, velocity } => (*mob == id).then_some(Some(*velocity)),
        WorldEvent::MobTurned { mob, .. }
        | WorldEvent::MobState { mob, .. }
        | WorldEvent::MobAttack { mob, .. }
        | WorldEvent::MobHit { mob, .. }
        | WorldEvent::MobRemoved { mob, .. } => (*mob == id).then_some(None),
        _ => None,
    };
    let run = |t: &mut Harness, now: &mut Instant, id: EntityId, secs: u32| -> Seen {
        let mut seen = Vec::new();
        for _ in 0..secs * 25 {
            *now += TICK;
            let events = to(&t.registry.tick(*now), 1);
            let told = events
                .iter()
                .filter_map(|event| Some((event.clone(), about(event, id)?)));
            seen.extend(told);
        }
        seen
    };
    // It never steps, nor is it told to.
    let still = |seen: &Seen| {
        let flat = |v: [f32; 3]| v[0] == 0.0 && v[2] == 0.0;
        seen.iter().all(|(_, velocity)| velocity.is_none_or(flat))
    };
    let any = |seen: &Seen, what: &dyn Fn(&WorldEvent) -> bool| seen.iter().any(|(e, _)| what(e));
    let acts = |e: &WorldEvent| {
        matches!(
            e,
            WorldEvent::MobTurned { .. }
                | WorldEvent::MobState { .. }
                | WorldEvent::MobAttack { .. }
                | WorldEvent::MobHit { .. }
                | WorldEvent::MobRemoved { .. }
        )
    };
    let mut npc = mob("npc", HEALTH);
    (npc.stance, npc.team) = (Stance::Immobile, 1);
    let born = t.registry.spawn_mobs(SessionId(1), npc, 1, now).unwrap();
    let (npc, at) = (born.mobs[0].entity, born.mobs[0].position);
    assert_eq!(
        (born.mobs[0].stance, born.mobs[0].team),
        (Stance::Immobile, 1)
    );
    step(&mut t, 1, [at[0] - 1.5, at[1], at[2]]);
    let east = std::f32::consts::FRAC_PI_2;
    let shot = Strike::Shot {
        origin: [at[0] - 1.5, at[1] + 1.5, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    for strike in [Strike::Swing { yaw: Some(east) }, Strike::Ability, shot] {
        let blow = flat_hit(1_000_000);
        let struck = t
            .registry
            .strike(SessionId(1), strike, Some(&blow), now, &everyone);
        let struck = struck.unwrap();
        let told = to(&struck.events, 1);
        assert!(
            struck.hits == 0 && told.iter().all(|e| about(e, npc).is_none()),
            "{told:?}"
        );
    }
    let beside = run(&mut t, &mut now, npc, 10);
    assert!(still(&beside) && !any(&beside, &acts), "{beside:?}");
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // A turret whose gate reaches 4: with Alice far it neither wanders nor turns.
    let kind = MobKind {
        attack: libretrv_world::MobAttack::Melee,
        bounds: libretrv_world::mobs::MOB_BOUNDS,
        gravity: libretrv_world::mobs::MOB_GRAVITY,
        reach: 4.0,
        moves: Vec::new(),
        plan: None,
        zone_plan: None,
        prefab: Arc::default(),
        body: None,
        hit: None,
        walks: true,
        stance: Stance::Turret,
    };
    let turret = mob("turret", HEALTH).with_kind(&kind);
    assert!(!turret.walks);
    let born = t.registry.spawn_mobs(SessionId(1), turret, 1, now).unwrap();
    let (turret, at, yaw) = (born.mobs[0].entity, born.mobs[0].position, born.mobs[0].yaw);
    step(&mut t, 1, [at[0] + 40.0, at[1], at[2]]);
    let alone = run(&mut t, &mut now, turret, 6);
    assert!(still(&alone) && !any(&alone, &acts), "{alone:?}");
    // Behind it within its reach, it takes her, turns to her and swings, never stepping.
    let behind = yaw + std::f32::consts::PI;
    step(
        &mut t,
        1,
        [
            at[0] + 2.7 * behind.sin(),
            at[1],
            at[2] + 2.7 * behind.cos(),
        ],
    );
    let near = run(&mut t, &mut now, turret, 3);
    let chase = MobState::Chase { target: alice };
    let turned = |e: &WorldEvent| match e {
        WorldEvent::MobTurned { yaw, .. } | WorldEvent::MobMoved { yaw, .. } => {
            let off = (yaw - behind).rem_euclid(std::f32::consts::TAU);
            off.min(std::f32::consts::TAU - off) < 0.2
        }
        _ => false,
    };
    assert!(any(
        &near,
        &|e| matches!(e, WorldEvent::MobState { state, .. } if *state == chase)
    ));
    assert!(
        any(&near, &|e| matches!(e, WorldEvent::MobAttack { .. })),
        "{near:?}"
    );
    assert!(any(&near, &turned) && still(&near), "{near:?}");
    // Beyond its reach it faces her where it stands, then gives up there: no walk home.
    step(&mut t, 1, [at[0] - 9.0, at[1], at[2]]);
    let far = run(&mut t, &mut now, turret, 8);
    let told = |e: &WorldEvent| match e {
        WorldEvent::MobState { state, .. } => Some(*state),
        _ => None,
    };
    let idle = |e: &WorldEvent| told(e) == Some(MobState::Idle);
    let gave_up = |e: &WorldEvent| told(e) == Some(MobState::GiveUp);
    assert!(
        any(&far, &idle) && !any(&far, &gave_up) && still(&far),
        "{far:?}"
    );
}
