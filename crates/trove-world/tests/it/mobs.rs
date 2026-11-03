//! Spawned mobs (docs/refactor.md step 5.2): births beside a player with ids from the registry's
//! counter, their activations, what a player who comes later is shown of them, their removal and
//! the bound per world. troved turns these events into messages; the tests read the events.

use std::time::{Duration, Instant};

use trove_world::mobs::{TICK, distance, mob_place};
use trove_world::{
    EntityId, MobSeed, MobState, MobView, PlayerSeed, Position, Rotation, SessionId, Strike,
    WorldError, WorldEvent,
};

use crate::common::{FixedTierWorld, Harness, firefly_attack, mob, recipients, to, tuning};

/// A mob's health at birth in these tests, the hub fae's (OBSERVED in S1's births).
const HEALTH: f64 = 1100.0;

fn fae() -> MobSeed {
    mob("fae", HEALTH)
}

/// The kinds of `events`, for a player's view of a newcomer's mobs.
fn kinds(events: &[WorldEvent]) -> Vec<&'static str> {
    events
        .iter()
        .map(|event| match event {
            WorldEvent::MobSpawned(_) => "spawned",
            WorldEvent::MobActivated { .. } => "activated",
            WorldEvent::MobMoved { .. } => "moved",
            WorldEvent::MobState { .. } => "state",
            WorldEvent::MobHealth { .. } => "health",
            _ => "other",
        })
        .collect()
}

#[test]
fn spawned_mobs_reach_the_world_and_later_arrivals_until_despawned() {
    let (offsets, combat, ai) = (&tuning().admin_spawn.offsets, tuning().combat, tuning().ai);
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let (carol, dave) = (t.account("Carol"), t.account("Dave"));
    let now = Instant::now();
    // Nobody is in a world yet.
    assert!(matches!(
        t.registry.spawn_mobs(SessionId(1), fae(), 1, now),
        Err(WorldError::UnknownSession(SessionId(1)))
    ));
    assert!(matches!(
        t.registry.despawn_mobs(SessionId(1), now),
        Err(WorldError::UnknownSession(SessionId(1)))
    ));
    // Alice is entity 1 and Bob 2, the counter's first.
    t.join(1, alice);
    t.join(2, bob);
    let at = Position::new(1.5, 32.0, -0.5);
    t.registry
        .move_player(SessionId(1), at, Rotation::default(), [0.0; 3])
        .unwrap();

    // Two mobs beside Alice, on block centres facing her, told to both players. Their ids are the
    // counter's next, each ability's after its mob's.
    let spawned = t.registry.spawn_mobs(SessionId(1), fae(), 2, now).unwrap();
    assert_eq!(spawned.world, t.hub);
    assert_eq!(spawned.told, [SessionId(1), SessionId(2)]);
    let expected: Vec<MobView> = [(3, offsets[0]), (5, offsets[1])]
        .into_iter()
        .map(|(id, offset)| {
            let (mut position, mut home, yaw) = mob_place(at, offset);
            // Each stands on the ground under its spot (trove_world::mobs::settle): this fixture's
            // plaza block has no material and stops nothing, so the stone under it, a block lower.
            position[1] -= 1.0;
            home[1] -= 1;
            MobView {
                entity: EntityId(id),
                ability: EntityId(id + 1),
                kind: "fae".into(),
                position,
                home,
                yaw,
                max_health: HEALTH,
                slots: Vec::new(),
                speed: tuning().ai.speed,
                tags: Vec::new(),
                name: None,
                owner: None,
            }
        })
        .collect();
    assert_eq!(spawned.mobs, expected);
    let births: Vec<WorldEvent> = expected
        .iter()
        .cloned()
        .map(WorldEvent::MobSpawned)
        .collect();
    for session in [1, 2] {
        assert_eq!(to(&spawned.events, session), births);
    }
    assert_eq!(t.hub().mob_count(), 2);
    assert_eq!(t.hub().mob(EntityId(5)), Some(&expected[1]));
    assert_eq!(
        t.hub().mobs().collect::<Vec<_>>(),
        [&expected[0], &expected[1]]
    );

    // The activations go to the players told who are still there: Bob left meanwhile.
    t.registry.leave(&mut t.store, SessionId(2)).unwrap();
    let activated = t
        .registry
        .activate_mobs(t.hub, &[EntityId(3), EntityId(5)], &spawned.told);
    assert_eq!(recipients(&activated).into_iter().collect::<Vec<_>>(), [1]);
    assert_eq!(
        to(&activated, 1),
        [EntityId(3), EntityId(5)].map(|mob| WorldEvent::MobActivated { mob })
    );

    // Carol comes later: per mob its birth and its activation, nothing more while the mobs are
    // where and as they were born.
    t.join(3, carol);
    let shown = t.registry.show_mobs(SessionId(3), now).unwrap();
    assert_eq!(
        to(&shown, 3),
        [
            WorldEvent::MobSpawned(expected[0].clone()),
            WorldEvent::MobActivated { mob: EntityId(3) },
            WorldEvent::MobSpawned(expected[1].clone()),
            WorldEvent::MobActivated { mob: EntityId(5) },
        ]
    );
    assert_eq!(recipients(&shown).len(), 1, "Carol alone");

    // Alice's ability hurts both, and they chase her once awake. Dave, who comes after, is shown
    // each where it runs, chasing Alice, with the health the hit left.
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, now, &|_| true)
        .unwrap();
    assert_eq!(hit.hits, 2);
    let left: Vec<f64> = to(&hit.events, 1)
        .into_iter()
        .map(|event| match event {
            WorldEvent::MobHit { health_after, .. } => health_after,
            other => panic!("a mob's hit: {other:?}"),
        })
        .collect();
    assert!(
        left.iter()
            .all(|health| *health <= HEALTH - combat.player_damage * combat.ability_factor)
    );
    t.registry.tick(now + ai.wake);
    t.join(4, dave);
    let later = now + ai.wake + Duration::from_millis(100);
    let shown = to(&t.registry.show_mobs(SessionId(4), later).unwrap(), 4);
    assert_eq!(
        kinds(&shown),
        [
            "spawned",
            "activated",
            "moved",
            "state",
            "health",
            "spawned",
            "activated",
            "moved",
            "state",
            "health"
        ]
    );
    for (mob, health) in [(EntityId(3), left[0]), (EntityId(5), left[1])] {
        assert!(shown.contains(&WorldEvent::MobState {
            mob,
            state: MobState::Chase {
                target: EntityId(1)
            }
        }));
        assert!(shown.contains(&WorldEvent::MobHealth { mob, health }));
    }
    for event in &shown {
        if let WorldEvent::MobMoved { velocity, .. } = event {
            assert!((velocity[0].hypot(velocity[2]) - ai.chase_speed()).abs() < 1e-3);
        }
    }

    // !despawn: every player present is told, the next arrival gets none, and a late activation
    // sends nothing.
    let removed = t.registry.despawn_mobs(SessionId(1), later).unwrap();
    assert_eq!(removed.removed, 2);
    for session in [1, 3, 4] {
        let gone: Vec<EntityId> = to(&removed.events, session)
            .into_iter()
            .map(|event| match event {
                WorldEvent::MobRemoved { mob, .. } => mob,
                other => panic!("a removal: {other:?}"),
            })
            .collect();
        assert_eq!(gone, [EntityId(3), EntityId(5)]);
    }
    assert!(
        t.registry
            .activate_mobs(t.hub, &[EntityId(3)], &[SessionId(1)])
            .is_empty()
    );
    assert_eq!(
        t.registry
            .despawn_mobs(SessionId(1), later)
            .unwrap()
            .removed,
        0
    );
    assert!(
        t.registry
            .show_mobs(SessionId(4), later)
            .unwrap()
            .is_empty()
    );
    assert_eq!(t.hub().mob_count(), 0);
}

#[test]
fn a_world_keeps_a_bounded_number_of_mobs() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let now = Instant::now();
    let spider = || mob("spider", HEALTH);
    let (offsets, max) = (tuning().admin_spawn.offsets.len(), tuning().world.max_mobs);
    // One spawn places at most one mob per offset.
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), spider(), 10, now)
        .unwrap();
    assert_eq!(spawned.mobs.len(), offsets);
    while t.hub().mob_count() + offsets <= max {
        t.registry
            .spawn_mobs(SessionId(1), spider(), 5, now)
            .unwrap();
    }
    let held = t.hub().mob_count();
    assert!(held <= max);
    let next = t.registry.next_entity_id();
    assert!(matches!(
        t.registry.spawn_mobs(SessionId(1), spider(), 5, now),
        Err(WorldError::TooManyMobs { world, held: kept }) if world == t.hub && kept == held
    ));
    assert_eq!(t.hub().mob_count(), held);
    // The refusal drew no id.
    assert_eq!(t.registry.next_entity_id(), EntityId(next.0 + 1));
    // A seed without a usable health is refused before anything.
    for health in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        assert!(matches!(
            t.registry
                .spawn_mobs(SessionId(1), mob("spider", health), 1, now),
            Err(WorldError::InvalidMaxHealth)
        ));
    }
}

#[test]
fn a_hurt_mob_that_gave_up_is_whole_again_at_home() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    // Bob's client still loads the world: he is told everything and never chased.
    let bob = PlayerSeed::new(bob).with_loading(true);
    t.registry
        .join_hub(&mut t.store, SessionId(2), bob)
        .unwrap();
    let start = Instant::now();
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), fae(), 1, start)
        .unwrap();
    let mob = spawned.mobs[0].clone();
    // Alice hurts it and leaves: it gives up and walks home.
    let hit = t
        .registry
        .strike(SessionId(1), Strike::Ability, None, start, &|_| true)
        .unwrap();
    assert!(matches!(
        to(&hit.events, 2)[..],
        [WorldEvent::MobHit { mob: id, died: false, .. }] if id == mob.entity
    ));
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut told = Vec::new();
    let mut now = start;
    while now < start + Duration::from_secs(20) {
        now += TICK;
        told.extend(to(&t.registry.tick(now), 2));
    }
    let home = WorldEvent::MobState {
        mob: mob.entity,
        state: MobState::Idle,
    };
    let idle = told.iter().position(|event| *event == home).expect("home");
    assert_eq!(
        told.get(idle + 1),
        Some(&WorldEvent::MobHealed {
            mob: mob.entity,
            health: mob.max_health,
        })
    );
}

#[test]
fn mobs_that_chase_one_player_stand_apart_around_it() {
    // Owner check O5 of 2026-10-23: five mobs after one player bunched into one spot.
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let her = [1.5, 32.0, -0.5];
    t.registry
        .move_player(
            SessionId(1),
            Position::new(her[0], her[1], her[2]),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    let spawned = t
        .registry
        .spawn_mobs(SessionId(1), fae(), 5, start)
        .unwrap();
    assert_eq!(spawned.mobs.len(), 5);
    // Four seconds of ticks: they wake, chase Alice, who stands still, and reach her.
    let mut now = start;
    for _ in 0..100 {
        now += TICK;
        t.registry.tick(now);
    }
    let shown = to(&t.registry.show_mobs(SessionId(1), now).unwrap(), 1);
    let places: Vec<[f32; 3]> = shown
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobMoved {
                position, velocity, ..
            } => {
                assert_eq!(*velocity, [0.0; 3], "standing");
                Some(*position)
            }
            _ => None,
        })
        .collect();
    assert_eq!(places.len(), 5);
    for (i, a) in places.iter().enumerate() {
        let reach = trove_content::tables::Behaviour::DEFAULT.reach;
        assert!(distance(*a, her) <= reach, "{a:?} within reach");
        for b in &places[i + 1..] {
            assert!(distance(*a, *b) >= 1.0, "{a:?} and {b:?} apart");
        }
    }
}

#[test]
fn a_fighting_shooters_slows_reach_a_later_arrival_as_they_stand() {
    use trove_world::MobAttack;

    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let start = Instant::now();
    let firefly = mob("firefly", HEALTH).with_attack(MobAttack::Ranged(firefly_attack()));
    let mob = t
        .registry
        .spawn_mobs(SessionId(1), firefly, 1, start)
        .unwrap()
        .mobs[0]
        .clone();
    // It fights Alice until it walks round her in a shot: both of its slows are on.
    let (mut walking, mut casting) = (false, false);
    let mut now = start;
    while !(walking && casting) {
        now += TICK;
        assert!(
            now < start + Duration::from_secs(60),
            "never walking in a shot"
        );
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobPace { slow, .. } => walking = slow.is_some(),
                WorldEvent::MobCast { slow, .. } => casting = slow.is_some(),
                WorldEvent::MobState { .. } => walking = false,
                _ => {}
            }
        }
    }
    // One who comes now is told its chase, then its walking slow and the shot's, each counting
    // the other as the players present were told them.
    let shown = to(&t.registry.show_mobs(SessionId(1), now).unwrap(), 1);
    let state = shown
        .iter()
        .position(|event| matches!(event, WorldEvent::MobState { .. }))
        .unwrap();
    let firefly = firefly_attack();
    assert_eq!(
        shown[state + 1..state + 3],
        [
            WorldEvent::MobPace {
                mob: mob.entity,
                slow: Some(firefly.walk_slow),
                casting: false,
                size: 1,
            },
            WorldEvent::MobCast {
                mob: mob.entity,
                ability: mob.ability,
                slow: Some(firefly.cast_slow),
                walking: true,
                size: 2,
            },
        ]
    );
}

/// Install-gated (`TROVE_INSTALL`), counts and field values only: the roster mobs' 0x0A capsules,
/// or for a Titan its box (Shadow Titans step W1), and the class bullets' 0xAE f7, f10 and f14
/// hold the census's (docs/abilities-plan.md step 6b).
#[test]
fn the_roster_reads_capsules_from_0x0a_and_the_class_bullets_hold_the_censuss_0xae_fields() {
    use trove_content::tables::UseKind;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").expect("its content");
    let kinds = &content.mob_kinds;
    let bodies: Vec<_> = kinds.values().filter_map(|kind| kind.body).collect();
    // Every mob but the Hydrakken, whose compound shape has no box wider than the roster's.
    assert_eq!((bodies.len(), kinds.len()), (66, 67));
    assert!(
        bodies
            .iter()
            .all(|body| (body.mask, body.group) == (208, 4))
    );
    let uses = &content.abilities;
    let (mut bullets, mut unturned_bullets) = (0, 0);
    for class in uses.classes() {
        for path in uses.class_abilities(class) {
            let Some(UseKind::Shooter(shooter)) = uses.get(path).map(|ability| &ability.kind)
            else {
                continue;
            };
            let unturned = path.contains("/icemage/") || path.ends_with("/basic_attack_bow");
            for bullet in &shooter.bullets {
                let prefab = content.prefabs.get(bullet);
                let Some(projectile) = prefab.and_then(|prefab| prefab.projectile.as_ref()) else {
                    continue;
                };
                bullets += 1;
                unturned_bullets += usize::from(unturned);
                assert_eq!((projectile.pierce, projectile.group), (0, 0x40), "{bullet}");
                assert!(!(unturned && projectile.faces_flight), "{bullet}");
            }
        }
    }
    // The ice mage's two and the bow's five, among the class shooters' 31.
    assert_eq!((unturned_bullets, bullets), (7, 31));
}

/// Install-gated (`TROVE_INSTALL`), slots and times only (Shadow Titans step W2): the Spike
/// Walker draws its sequences by its health, their gates and its timer. With a player at the front
/// of its box, at full health 1,000 draws 2 s apart give only its stomps and its curl, about
/// 2 : 2 : 1; at 45 % the big curl comes and the curl never; at 35 % its right, left, stamp combo
/// goes out each use at the end of the one before. A player 15 blocks off, past the stomps' r 10
/// but within the curl's r 20, draws the curl. The stomps' gate stands at its right front foot,
/// posed at rest as it stands: with its curls left out, a player 9.5 blocks past that foot, past
/// r 10 from its feet, draws a stomp the moment it wakes. Its Spikebots are left out, as their
/// touch hurts.
#[test]
fn a_titan_draws_its_sequences_by_health_gate_and_timer() {
    use std::sync::Arc;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    // A stomp's `interruptible` (FACT boss_spider.gsf).
    let end = 1.033;
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let mut now = Instant::now();
    // Its uses at `share` of its health, with Alice `across` and `ahead` of it in its frame (+x
    // to (cos yaw, −sin yaw)), its curls left out but where it `curls`: (seconds, slot).
    let mut fight = |share: f64, [across, ahead]: [f32; 2], draws: usize, curls: bool| {
        let start = now;
        let at = Position::new(1.5, 32.0, -0.5);
        let still = Rotation::default();
        t.registry
            .move_player(SessionId(1), at, still, [0.0; 3])
            .unwrap();
        let (_, mut seed) = content
            .titan_seed(1, trove_world::tower::Difficulty::Normal)
            .unwrap();
        seed.health = Some(seed.max_health * share);
        seed.swing.health_share = 0.0;
        seed.swing.factor = 0.0;
        // Nor do its uses on the engine (W5b), so that Alice lives through the draws.
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        stats[trove_world::combat::PHYSICAL_DAMAGE] = 0.0;
        seed.stats = trove_world::combat::CombatStats::from_values(stats);
        // Nor its Spikebots, whose touch hurts (S3b): none is drawn.
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        let out: &[usize] = if curls { &[5] } else { &[5, 6, 7] };
        for &index in out {
            plan.sequences[index].weight = 0;
        }
        seed.plan = Some(Arc::new(plan));
        let titan = t
            .registry
            .spawn_mobs(SessionId(1), seed, 1, start)
            .unwrap()
            .mobs[0]
            .clone();
        let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
        let (dx, dz) = (across * cos + ahead * sin, ahead * cos - across * sin);
        let before = Position::new(x + dx, y, z + dz);
        t.registry
            .move_player(SessionId(1), before, still, [0.0; 3])
            .unwrap();
        let mut uses = Vec::new();
        while uses.len() < draws {
            now += TICK;
            for event in to(&t.registry.tick(now), 1) {
                if let WorldEvent::MobAttack { slot, .. } = event {
                    uses.push(((now - start).as_secs_f32(), slot));
                }
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        uses
    };
    let full = fight(1.0, [0.0, 3.9], 1000, true);
    // But 5 s after a curl, its s1 f0 (S2a).
    let gap = |slot| if slot == 4 { 5.0 } else { 2.0 };
    assert!(
        full.windows(2)
            .all(|two| (two[1].0 - two[0].0 - gap(two[0].1)).abs() < 0.05)
    );
    let count = |slot| full.iter().filter(|(_, used)| *used == slot).count();
    let (left, right, curl) = (count(1), count(2), count(4));
    assert_eq!(left + right + curl, 1000, "only the stomps and the curl");
    assert!(
        (330..=470).contains(&left) && (330..=470).contains(&right),
        "{left} {right}"
    );
    assert!((140..=260).contains(&curl), "{curl}");
    let hurt = fight(0.45, [0.0, 3.9], 200, true);
    assert!(hurt.iter().all(|(_, slot)| *slot != 4) && hurt.iter().any(|(_, slot)| *slot == 5));
    let low = fight(0.35, [0.0, 3.9], 300, true);
    let combo = low.windows(3).find(|three| {
        three.iter().map(|use_| use_.1).eq([2, 1, 0]) && {
            let gap = |a: (f32, u8), b: (f32, u8)| (b.0 - a.0 - end).abs() <= TICK.as_secs_f32();
            gap(three[0], three[1]) && gap(three[1], three[2])
        }
    });
    assert!(combo.is_some(), "{low:?}");
    assert_eq!(fight(1.0, [0.0, 15.0], 1, true)[0].1, 4);
    let creature = "npc/shadowtitan/spikewalker";
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let foot = content.keys.rest(creature, "VFX_foot_front_R").unwrap();
    let [fx, _, fz] = foot.position.map(|axis| axis * scale);
    let out = fx.hypot(fz);
    assert!(out + 9.5 > 10.6, "{out}");
    let past = 1.0 + 9.5 / out;
    let (at, slot) = fight(1.0, [fx * past, fz * past], 1, false)[0];
    let wake = content.data.tuning().ai.wake.as_secs_f32();
    assert!(
        [1, 2].contains(&slot) && at <= wake + 2.0 * TICK.as_secs_f32(),
        "{at} {slot}"
    );
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step W5b): a Spike Walker at 80 %
/// in an adventure world, its target Alice 3 blocks before it. Its left stomp's `hit` takes Bob,
/// 3 blocks out from where its left front foot lands (posed at the hit, times its 0x2E f4), once,
/// for 1 × its PhysicalDamage (a made-up 7) in a mob's hit form, and leaves Carol, 6 blocks out,
/// as she is (she would stand 2 blocks from an unscaled foot). Its stamp takes 10 off the ground in
/// its window.
#[test]
fn a_titans_stomps_and_stamp_hit_on_the_engine_where_their_bones_land() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, PHYSICAL_DAMAGE};
    use trove_world::{HitForm, HitKind};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let mut players = Vec::new();
    for (session, name) in [(1, "Alice"), (2, "Bob"), (3, "Carol")] {
        let seed = PlayerSeed::new(t.account(name));
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        players.push(crate::common::joined_entity(&joined.unwrap(), session));
    }
    let [_, bob, carol] = players[..] else {
        unreachable!()
    };
    let (_, mut seed) = content
        .titan_seed(1, trove_world::tower::Difficulty::Normal)
        .unwrap();
    seed.health = Some(seed.max_health * 0.8);
    (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    stats[PHYSICAL_DAMAGE] = 7.0;
    seed.stats = CombatStats::from_values(stats);
    let start = Instant::now();
    let titan = t
        .registry
        .spawn_mobs(SessionId(1), seed, 1, start)
        .unwrap()
        .mobs[0]
        .clone();
    // The left front foot at the stomp's hit in the Titan's frame (+x to (cos yaw, −sin yaw)).
    let creature = "npc/shadowtitan/spikewalker";
    let path = (content.swings)
        .get(creature, "abilities/npc/shadowtitan/spikewalker_melee_left")
        .unwrap();
    let hit = path.hits().next().unwrap();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let [fx, _, fz] = path.at(hit).unwrap().position.map(|axis| axis * scale);
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let place = |across: f32, ahead: f32| {
        Position::new(
            x + across * cos + ahead * sin,
            y,
            z - across * sin + ahead * cos,
        )
    };
    let out = |far: f32| {
        let k = 1.0 + far / fx.hypot(fz);
        place(fx * k, fz * k)
    };
    for (session, at) in [(1, place(0.0, 3.0)), (2, out(3.0)), (3, out(6.0))] {
        let still = Rotation::default();
        t.registry
            .move_player(SessionId(session), at, still, [0.0; 3])
            .unwrap();
    }
    let mut seen: Vec<(f32, WorldEvent)> = Vec::new();
    let mut now = start;
    let use_of = |event: &WorldEvent| match event {
        WorldEvent::MobAttack { mob, slot, .. } if *mob == titan.entity => Some(*slot),
        _ => None,
    };
    // Each first use of `slot`: when, and what came until its next use.
    let window = |seen: &[(f32, WorldEvent)], slot| {
        let begin = seen.iter().position(|(_, e)| use_of(e) == Some(slot))?;
        let rest = &seen[begin + 1..];
        let end = rest.iter().position(|(_, e)| use_of(e).is_some())?;
        Some((seen[begin].0, rest[..end].to_vec()))
    };
    while [1, 0].iter().any(|&slot| window(&seen, slot).is_none()) {
        assert!(now - start < Duration::from_secs(120), "no stomp and stamp");
        now += TICK;
        let at = (now - start).as_secs_f32();
        seen.extend(to(&t.registry.tick(now), 1).into_iter().map(|e| (at, e)));
    }
    let hurt = |events: &[(f32, WorldEvent)]| -> Vec<(f32, EntityId, f64)> {
        let titans = events.iter().filter_map(|(at, event)| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                form,
                amount,
                ..
            } if *attacker == titan.entity => {
                assert_eq!((*kind, *form), (HitKind::Mob, HitForm::Direct));
                Some((*at, *victim, *amount))
            }
            _ => None,
        });
        titans.collect()
    };
    let (stomped, after) = window(&seen, 1).unwrap();
    let stomp = hurt(&after);
    let on_bob: Vec<_> = stomp.iter().filter(|hurt| hurt.1 == bob).collect();
    assert_eq!(on_bob.len(), 1, "{stomp:?}");
    let late = on_bob[0].0 - stomped - hit;
    assert!((-1e-3..=TICK.as_secs_f32()).contains(&late), "{late}");
    assert_eq!(on_bob[0].2, 7.0);
    assert!(stomp.iter().all(|hurt| hurt.1 != carol), "{stomp:?}");
    let (stamped, after) = window(&seen, 0).unwrap();
    let worn: Vec<f32> = (after.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::BlockDamaged {
                amount: 10, hitter, ..
            } if *hitter == titan.entity => Some(at - stamped),
            _ => None,
        })
        .collect();
    let window_of = 2.1 - 1e-3..=2.333 + TICK.as_secs_f32();
    assert!(
        !worn.is_empty() && worn.iter().all(|at| window_of.contains(at)),
        "{worn:?}"
    );
}

/// Install-gated (`TROVE_INSTALL`), slots only (Shadow Titans step W3): the Daughter of the Moon
/// at 79 % moves from phase 0 to 1 at once (its 0x270: at most 80 %), so her first use is
/// `luna_transition_sheath_sword`, phase 1's only sequence; when that use ends she is in phase 2,
/// and every use after is one of its pistols'. Whole, she stays in phase 0 and uses its swords.
#[test]
fn a_titans_phase_moves_on_by_its_health_then_by_its_transitions_use() {
    use std::sync::Arc;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let slots = (content.prefabs.get("npc/shadowtitan/luna"))
        .unwrap()
        .brain_abilities();
    let slot = |name: &str| {
        let path = format!("abilities/npc/shadowtitan/{name}");
        let at = slots
            .iter()
            .position(|ability| ability.eq_ignore_ascii_case(&path));
        u8::try_from(at.unwrap()).unwrap()
    };
    let mut now = Instant::now();
    // Her first `count` uses at `share` of her health, Alice 3 blocks before her.
    let mut uses = |share: f64, count: usize| {
        let start = now;
        let still = Rotation::default();
        let at = Position::new(1.5, 32.0, -0.5);
        t.registry
            .move_player(SessionId(1), at, still, [0.0; 3])
            .unwrap();
        let (_, mut seed) = content
            .titan_seed(6, trove_world::tower::Difficulty::Normal)
            .unwrap();
        seed.health = Some(seed.max_health * share);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        stats[trove_world::combat::PHYSICAL_DAMAGE] = 0.0;
        seed.stats = trove_world::combat::CombatStats::from_values(stats);
        let titan = t
            .registry
            .spawn_mobs(SessionId(1), seed, 1, start)
            .unwrap()
            .mobs[0]
            .clone();
        let [x, y, z] = titan.position;
        let ahead = Position::new(x + titan.yaw.sin() * 3.0, y, z + titan.yaw.cos() * 3.0);
        t.registry
            .move_player(SessionId(1), ahead, still, [0.0; 3])
            .unwrap();
        let mut used = Vec::new();
        while used.len() < count {
            assert!(now - start < Duration::from_secs(120), "{used:?}");
            now += TICK;
            for event in to(&t.registry.tick(now), 1) {
                if let WorldEvent::MobAttack { slot, .. } = event {
                    used.push(slot);
                }
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        used
    };
    let hurt = uses(0.79, 8);
    let pistols = [
        "luna_pistol_melee",
        "luna_pistol_spray",
        "luna_pistol_chargeupshot",
    ]
    .map(slot);
    assert_eq!(hurt[0], slot("luna_transition_sheath_sword"), "{hurt:?}");
    assert!(
        hurt[1..].iter().all(|used| pistols.contains(used)),
        "{hurt:?}"
    );
    let swords = [
        "luna_sword_launcher",
        "luna_sword_combo",
        "luna_sword_melee",
    ]
    .map(slot);
    let whole = uses(1.0, 8);
    assert!(whole.iter().all(|used| swords.contains(used)), "{whole:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S1a): a Spike Walker that
/// walks at Alice, kept 21 blocks ahead, spawns `spikefootstep_effect` at its right front, left
/// back, left front and right back foot 0.5, 0.667, 1.833 and 2.0 s on, each gone 2 s later (its
/// spawner's f8). At 80 %, Alice circling it 3 blocks out, its stamp's yaw follows her until
/// 0.3 s, holds until 3.333 s, and follows again. The Prophet's tear spawn, which launches its
/// tears, is not engine-ready.
#[test]
fn a_titans_walk_spawns_its_footsteps_at_its_feet_and_its_stamp_holds_its_yaw() {
    use std::sync::Arc;
    use trove_world::mobs::angle_between;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let ready = |name: &str| {
        let path = format!("abilities/npc/shadowtitan/{name}");
        trove_content::tables::Readiness::of_chain(&path, &content.prefabs).chain_ready()
    };
    assert!(ready("spikewalker_spikefootstep_frontleft_spawn"));
    assert!(!ready("prophet_crying_projectile_spawn"));
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let still = Rotation::default();
    let mut now = Instant::now();
    // A Titan at `share` of its health whose hits deal nothing, Alice `away` blocks before it.
    let titan = |t: &mut Harness, share: f64, away: f32, now: Instant| {
        let at = Position::new(1.5, 32.0, -0.5);
        t.registry
            .move_player(SessionId(1), at, still, [0.0; 3])
            .unwrap();
        let (_, mut seed) =
            (content.titan_seed(1, trove_world::tower::Difficulty::Normal)).unwrap();
        seed.health = Some(seed.max_health * share);
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        stats[trove_world::combat::PHYSICAL_DAMAGE] = 0.0;
        seed.stats = trove_world::combat::CombatStats::from_values(stats);
        let titan = t
            .registry
            .spawn_mobs(SessionId(1), seed, 1, now)
            .unwrap()
            .mobs[0]
            .clone();
        let [x, y, z] = titan.position;
        let ahead = Position::new(x + titan.yaw.sin() * away, y, z + titan.yaw.cos() * away);
        t.registry
            .move_player(SessionId(1), ahead, still, [0.0; 3])
            .unwrap();
        titan
    };
    let walker = titan(&mut t, 1.0, 21.0, now);
    let ([x, y, z], (sin, cos)) = (walker.position, walker.yaw.sin_cos());
    let mut her = Position::new(x + 21.0 * sin, y, z + 21.0 * cos);
    // Its course as first told (time, place, velocity), and its footsteps (time, place), for 4 s.
    let (mut steps, mut gone) = (Vec::new(), Vec::new());
    let mut course: Option<(Instant, [f32; 3], [f32; 3])> = None;
    for _ in 0..100 {
        if let Some((_, _, [vx, _, vz])) = course {
            let step = TICK.as_secs_f32();
            her = Position::new(her.x + vx * step, her.y, her.z + vz * step);
            t.registry
                .move_player(SessionId(1), her, still, [vx, 0.0, vz])
                .unwrap();
        }
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if mob == walker.entity && course.is_none() && velocity != [0.0; 3] => {
                    course = Some((now, position, velocity));
                }
                WorldEvent::AbilityEntitySpawned(view)
                    if view.prefab.ends_with("footstep_effect") =>
                {
                    steps.push((now, view.position, view.entity));
                }
                WorldEvent::AbilityEntityGone { entity, .. } => gone.push((now, entity)),
                _ => {}
            }
        }
    }
    let (off, [x, _, z], [vx, _, vz]) = course.unwrap();
    let (sin, cos) = vx.atan2(vz).sin_cos();
    // Each foot's time, side (+ its left) and whether it is a front one.
    let feet = [
        (0.5, -1.0, true),
        (0.667, 1.0, false),
        (1.833, 1.0, true),
        (2.0, -1.0, false),
    ];
    assert!(steps.len() >= feet.len(), "{steps:?}");
    let (born, _, first) = steps[0];
    let went = gone
        .iter()
        .find(|(_, entity)| *entity == first)
        .map(|(at, _)| *at - born);
    let lasts = 2.0..=2.0 + TICK.as_secs_f32();
    assert!(
        went.is_some_and(|went| lasts.contains(&went.as_secs_f32())),
        "{went:?}"
    );
    for ((at, [px, _, pz], _), (when, side, front)) in steps.into_iter().zip(feet) {
        let secs = (at - off).as_secs_f32();
        assert!(
            (-1e-3..=TICK.as_secs_f32()).contains(&(secs - when)),
            "{secs}"
        );
        let (dx, dz) = (px - x - vx * secs, pz - z - vz * secs);
        let (across, ahead) = (dx * cos - dz * sin, dx * sin + dz * cos);
        let place = across * side > 3.0 && (ahead > 3.0) == front && ahead > -1.5;
        assert!(place, "{across} {ahead}");
    }
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // Alice runs round it at 2 rad/s; its yaw at each tick from its stamp's use, and her bearing.
    let stamper = titan(&mut t, 0.8, 3.0, now);
    let ([x, y, z], mut yaw, mut angle) = (stamper.position, stamper.yaw, 0.0f32);
    let (mut stamped, mut seen) = (None, Vec::new());
    while stamped.is_none_or(|from: Instant| now - from < Duration::from_secs(4)) {
        assert!(seen.len() < 3000, "no stamp");
        angle += 2.0 * TICK.as_secs_f32();
        let at = Position::new(x + 3.0 * angle.sin(), y, z + 3.0 * angle.cos());
        let way = [6.0 * angle.cos(), 0.0, -6.0 * angle.sin()];
        t.registry
            .move_player(SessionId(1), at, still, way)
            .unwrap();
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobTurned { mob, yaw: to }
                | WorldEvent::MobMoved { mob, yaw: to, .. }
                    if mob == stamper.entity =>
                {
                    yaw = to
                }
                WorldEvent::MobAttack { mob, slot: 0, .. } if mob == stamper.entity => {
                    stamped = stamped.or(Some(now));
                }
                _ => {}
            }
        }
        seen.push((stamped.map(|from| (now - from).as_secs_f32()), yaw, angle));
    }
    let tick = TICK.as_secs_f32();
    let within = |from: f32, to: f32| {
        let at = seen
            .iter()
            .filter(move |(t, ..)| t.is_some_and(|t| t >= from && t < to));
        at.map(|&(_, yaw, angle)| (yaw, angle_between(yaw, angle)))
    };
    assert!(within(0.15, 0.3).all(|(_, off)| off < 0.3));
    let held: Vec<(f32, f32)> = within(0.3 + tick, 3.333).collect();
    assert!(held.iter().all(|(yaw, _)| *yaw == held[0].0), "{held:?}");
    assert!(held.iter().any(|(_, off)| *off > 1.0));
    assert!(within(3.333 + 2.0 * tick, 3.7).all(|(_, off)| off < 0.3));
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S1b): a Spike Walker at 80 %
/// in an adventure world, Alice 3 blocks before it over a trench dug across the ground. Its
/// stamp's one block change puts spikes on the ground in the 6 × 3 cells before its effect whose
/// middle its wedge holds (the install's half widths 3, 3 long), but where stomps put them already
/// and over the trench, which stays air. Alice, stepping onto them, takes 5 % of her most health.
/// They never go back, while the first stomp's or footstep's cell goes back to air 60 s on. The
/// draws are the instance's dice's: the stamp comes in the first 39 s.
#[test]
fn a_titans_stamp_lays_its_patch_for_good_and_its_steps_spikes_go_back() {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use trove_world::combat::HitKind;
    use trove_world::{Block, BlockPos};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let spikes = content.blocks.item_block("placeable/block/gameplay/spikes");
    let spikes = Block::Palette(spikes.unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, trove_world::worlds::ZoneLevel::NOVICE)
        .unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    let (ground, still) = (crate::common::SURFACE, Rotation::default());
    let mut now = Instant::now();
    let place = |t: &mut Harness, x: f32, z: f32| {
        let at = Position::new(x, ground as f32 + 1.0, z);
        let moved = t.registry.move_player(SessionId(1), at, still, [0.0; 3]);
        to(&moved.unwrap(), 1)
    };
    // Its hits deal nothing.
    let (_, mut seed) = (content.titan_seed(1, trove_world::tower::Difficulty::Normal)).unwrap();
    seed.health = Some(seed.max_health * 0.8);
    (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    stats[trove_world::combat::PHYSICAL_DAMAGE] = 0.0;
    seed.stats = trove_world::combat::CombatStats::from_values(stats);
    let titan = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let [x, _, z] = titan.mobs[0].position;
    place(&mut t, x, z + 3.0);
    // The cells over the trench.
    let (fx, fz) = (x.floor() as i32, z.floor() as i32);
    let over: BTreeSet<BlockPos> = (1..10)
        .map(|d| BlockPos::new(fx, ground + 1, fz + d))
        .collect();
    for pos in &over {
        t.edit(1, BlockPos::new(pos.x, ground, pos.z), Block::Air)
            .unwrap();
    }
    // Each block change with its time, and the stamp's effect (time, place, yaw), for 100 s.
    let (mut changes, mut stamp) = (Vec::new(), None);
    for _ in 0..2_500 {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::BlocksChanged(changed) => {
                    let cells = changed.iter().map(|change| (change.pos, change.block));
                    changes.push((now, cells.collect::<Vec<_>>()));
                }
                WorldEvent::AbilityEntitySpawned(view)
                    if view.prefab.ends_with("spikestamp_effect") && stamp.is_none() =>
                {
                    stamp = Some((now, view.position, view.yaw.unwrap_or(0.0)));
                }
                _ => {}
            }
        }
        // Onto the patch at the next tick: a spike's hit, 5 % of her most health; then off it.
        let Some((at, ..)) = stamp.filter(|(at, ..)| now - *at == TICK) else {
            continue;
        };
        let (_, cells) = changes.iter().find(|(when, _)| *when == at).unwrap();
        let pos: BlockPos = cells[0].0;
        let told = place(&mut t, pos.x as f32 + 0.5, pos.z as f32 + 0.5);
        let hit = |event: &WorldEvent| match event {
            WorldEvent::PlayerHurt { kind, amount, .. } => {
                *kind == HitKind::Trap && (amount / max * 1000.0).round() == 50.0
            }
            _ => false,
        };
        assert!(told.iter().any(hit), "{told:?}");
        place(&mut t, x, z - 12.0);
    }
    let (at, [ax, _, az], yaw) = stamp.unwrap();
    assert!(now - at > Duration::from_secs(61), "a stamp late");
    let mut stamped = changes.iter().filter(|(when, _)| *when == at);
    let (_, laid) = stamped.next().unwrap();
    assert!(stamped.next().is_none(), "one block change");
    // The cells on the ground whose middle lies within 3 aside of its effect and 0 to 3 ahead.
    let y = ground + 1;
    let (sin, cos) = yaw.sin_cos();
    let mut patch = BTreeSet::new();
    for (cx, cz) in (-5..=5).flat_map(|dx| (-5..=5).map(move |dz| (ax as i32 + dx, az as i32 + dz)))
    {
        let (dx, dz) = (cx as f32 + 0.5 - ax, cz as f32 + 0.5 - az);
        let (ahead, aside) = (dx * sin + dz * cos, dx * cos - dz * sin);
        if (0.0..=3.0).contains(&ahead) && aside.abs() <= 3.0 {
            patch.insert(BlockPos::new(cx, y, cz));
        }
    }
    assert_eq!(patch.len(), 18);
    let before = changes.iter().filter(|(when, _)| *when < at);
    let spiked: BTreeSet<BlockPos> = before
        .flat_map(|(_, cells)| cells.iter().map(|c| c.0))
        .collect();
    let laid_at: BTreeSet<BlockPos> = laid.iter().map(|(pos, _)| *pos).collect();
    assert!(laid.iter().all(|(_, block)| *block == spikes));
    let left = patch
        .iter()
        .filter(|pos| !over.contains(pos) && !spiked.contains(pos));
    assert_eq!(laid_at, left.copied().collect());
    assert!(patch.intersection(&over).count() >= 3, "{patch:?}");
    // The stamp's cells never change again; the first other one is air 60 s on.
    for (_, cells) in changes.iter().filter(|(when, _)| *when > at) {
        assert!(cells.iter().all(|(pos, _)| !laid_at.contains(pos)));
    }
    let (from, cells) = changes.iter().find(|(when, _)| *when != at).unwrap();
    let (from, pos) = (*from, cells[0].0);
    let mut later = changes.iter().filter(|(when, _)| *when > from);
    let back = later
        .find(|(_, c)| c.iter().any(|&(at, _)| at == pos))
        .unwrap();
    assert_eq!(back.0 - from, Duration::from_secs(60));
    assert!(back.1.contains(&(pos, Block::Air)), "{back:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S2a): a whole Spike Walker,
/// Alice 15 blocks before it, uses its curl first (slot 4, today's move). Alice then runs round
/// where it stood, 21 blocks out, past every gate. It stands from the curl's `movespeed_0`
/// (0.067 s) until its end state's `movespeed_100`, 1.3 s after the use's end at 5 s, and keeps
/// its yaw from its `rotate_off` until the end state's `rotate_on`, 1.333 s in; then it walks
/// and turns to her again. It uses nothing before it walks. A Dreadnought's stomp (s1 f0 2.5 s,
/// f8 8 s) never comes again within 10.5 s.
#[test]
fn a_titans_curl_stands_through_its_end_state_and_a_timed_use_cools_from_its_end() {
    use std::sync::Arc;
    use trove_world::mobs::angle_between;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let (born, tick) = (Instant::now(), TICK.as_secs_f32());
    // Alice `away` blocks from `at` at the bearing `angle`, running round it at `speed`.
    let put = |t: &mut Harness, [x, y, z]: [f32; 3], away: f32, angle: f32, speed: f32| {
        let at = Position::new(x + away * angle.sin(), y, z + away * angle.cos());
        let way = [speed * angle.cos(), 0.0, -speed * angle.sin()];
        let still = Rotation::default();
        t.registry
            .move_player(SessionId(1), at, still, way)
            .unwrap();
    };
    // The Titan of `floor`, whole, whose hits deal nothing, Alice `away` blocks before it.
    let titan = |t: &mut Harness, floor: usize, away: f32, now: Instant| {
        put(t, [1.5, 32.0, -0.5], 0.0, 0.0, 0.0);
        let (_, mut seed) =
            (content.titan_seed(floor, trove_world::tower::Difficulty::Normal)).unwrap();
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        stats[trove_world::combat::PHYSICAL_DAMAGE] = 0.0;
        seed.stats = trove_world::combat::CombatStats::from_values(stats);
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        put(t, spawned.mobs[0].position, away, spawned.mobs[0].yaw, 0.0);
        spawned.mobs[0].clone()
    };
    let walker = titan(&mut t, 1, 15.0, born);
    // From its curl on: its course and yaw as last told, and Alice's bearing from where it stood.
    let (mut now, mut course, mut yaw, mut angle) = (born, [0.0f32; 3], walker.yaw, walker.yaw);
    let (mut curled, mut seen, mut used) = (None::<Instant>, Vec::new(), Vec::new());
    while curled.is_none_or(|from| now - from < Duration::from_secs(8)) {
        assert!(now - born < Duration::from_secs(30), "no curl");
        if curled.is_some() {
            angle += 0.3 * tick;
            put(&mut t, walker.position, 21.0, angle, 6.3);
        }
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob,
                    yaw: to,
                    velocity,
                    ..
                }
                | WorldEvent::MobPosition {
                    mob,
                    yaw: to,
                    velocity,
                    ..
                } if mob == walker.entity => (course, yaw) = (velocity, to),
                WorldEvent::MobVelocity { mob, velocity } if mob == walker.entity => {
                    course = velocity;
                }
                WorldEvent::MobTurned { mob, yaw: to } if mob == walker.entity => yaw = to,
                WorldEvent::MobAttack { mob, slot, .. } if mob == walker.entity => {
                    if let Some(from) = curled {
                        used.push((now - from).as_secs_f32());
                    } else {
                        assert_eq!(slot, 4);
                        curled = Some(now);
                    }
                }
                _ => {}
            }
        }
        if let Some(from) = curled {
            seen.push((
                (now - from).as_secs_f32(),
                course,
                yaw,
                angle_between(yaw, angle),
            ));
        }
    }
    let within = |from: f32, to: f32| {
        let at = seen.iter().filter(move |(t, ..)| *t >= from && *t < to);
        at.map(|&(_, course, yaw, off)| (course, yaw, off))
    };
    assert!(within(0.067 + 2.0 * tick, 6.3).all(|(course, ..)| course == [0.0; 3]));
    assert!(within(6.3, 6.3 + 3.0 * tick).any(|(course, ..)| course != [0.0; 3]));
    let held: Vec<(f32, f32)> = within(2.0 * tick, 6.333)
        .map(|(_, y, off)| (y, off))
        .collect();
    assert!(held.iter().all(|(y, _)| *y == held[0].0), "{held:?}");
    assert!(held.iter().any(|(_, off)| *off > 1.0), "{held:?}");
    assert!(within(6.333 + 0.3, 7.0).all(|(.., off)| off < 0.3));
    assert!(used.iter().all(|at| *at > 6.3), "{used:?}");
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // The Dreadnought's stomp, Alice at the front of its box.
    let dreadnought = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let slots = dreadnought.brain_abilities();
    let stomp = slots.iter().position(|a| a.ends_with("dreadnought_stomp"));
    let (stomp, start) = (stomp.unwrap(), now);
    let dreadnought = titan(&mut t, 5, 3.9, now);
    let mut stomps = Vec::new();
    while stomps.len() < 3 {
        assert!(now - start < Duration::from_secs(400), "{stomps:?}");
        now += TICK;
        let stomped = to(&t.registry.tick(now), 1).into_iter().filter(|event| {
            matches!(event, WorldEvent::MobAttack { mob, slot, .. }
                if *mob == dreadnought.entity && usize::from(*slot) == stomp)
        });
        stomps.extend(stomped.map(|_| (now - start).as_secs_f32()));
    }
    assert!(
        stomps.windows(2).all(|two| two[1] - two[0] >= 10.5 - 1e-3),
        "{stomps:?}"
    );
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S2b): a Spike Walker at 80 %,
/// Alice 15 blocks before it, curls first (slot 4, on the engine). Its pulse puts
/// `porcupine_damage` on Bob, 5 blocks aside, and on Dave, 7 blocks straight above its feet
/// (within its reach of `VFX_body`, past it from its feet), once each, 3 s in, for 5 × its
/// PhysicalDamage (a made-up 7), and on Carol, 7 blocks aside, never; all three stand there from
/// 1 s to 4 s. Alice's shot (a made-up flat 1,000) takes a tenth in the curl of what it took before, and all again after its
/// end at 5 s, from 21 blocks, past every gate, where she steps at 4 s.
#[test]
fn a_titans_curl_takes_a_tenth_and_its_pulse_hits_once_within_its_reach() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, PHYSICAL_DAMAGE};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let players = [(1, "Alice"), (2, "Bob"), (3, "Carol"), (4, "Dave")];
    let [_, bob, _, dave] = players.map(|(session, name)| {
        let seed = PlayerSeed::new(t.account(name));
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        crate::common::joined_entity(&joined.unwrap(), session)
    });
    let (_, mut seed) = (content.titan_seed(1, trove_world::tower::Difficulty::Normal)).unwrap();
    seed.health = Some(seed.max_health * 0.8);
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    stats[PHYSICAL_DAMAGE] = 7.0;
    seed.stats = CombatStats::from_values(stats);
    let start = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap();
    let ([x, y, z], (sin, cos)) = (spawned.mobs[0].position, spawned.mobs[0].yaw.sin_cos());
    // Each player of a session (`ahead`, `aside`, `up`) blocks from where it was born.
    let put = |t: &mut Harness, players: [(u64, f32, f32, f32); 4]| {
        for (session, ahead, aside, up) in players {
            let (dx, dz) = (ahead * sin + aside * cos, ahead * cos - aside * sin);
            let (at, still) = (Position::new(x + dx, y + up, z + dz), Rotation::default());
            let moved = t
                .registry
                .move_player(SessionId(session), at, still, [0.0; 3]);
            moved.unwrap();
        }
    };
    let blow = trove_content::tables::DamageInfo {
        flat: 1_000,
        damage_type: 0,
        ..trove_content::tables::DamageInfo::DEFAULT
    };
    // What Alice's shot from `ahead` blocks before it takes off it.
    let shoot = |t: &mut Harness, ahead: f32, now| {
        let origin = [x + ahead * sin, y + 1.0, z + ahead * cos];
        let shot = Strike::Shot {
            origin,
            direction: [-sin, 0.0, -cos],
        };
        let struck = t
            .registry
            .strike(SessionId(1), shot, Some(&blow), now, &|_| true);
        let took = to(&struck.unwrap().events, 1).into_iter();
        let mut took = took.filter_map(|event| match event {
            WorldEvent::MobHit { amount, .. } => Some(amount),
            _ => None,
        });
        took.next().unwrap()
    };
    let away = [
        (2, -40.0, 0.0, 0.0),
        (3, -45.0, 0.0, 0.0),
        (4, -50.0, 0.0, 0.0),
    ];
    let [bob_away, carol_away, dave_away] = away;
    put(
        &mut t,
        [(1, 15.0, 0.0, 0.0), bob_away, carol_away, dave_away],
    );
    let before = shoot(&mut t, 15.0, start);
    let (mut now, mut curled, mut seen, mut shots) = (start, None, Vec::new(), Vec::new());
    while curled.is_none_or(|from| now - from < Duration::from_millis(5_500)) {
        assert!(now - start < Duration::from_secs(30), "no curl");
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            if let WorldEvent::MobAttack { slot, .. } = event {
                assert!(curled.is_none() && slot == 4, "{slot}");
                curled = Some(now);
            }
            seen.extend(curled.map(|from| ((now - from).as_secs_f32(), event)));
        }
        let at = curled.map_or(-1.0, |from| (now - from).as_secs_f32());
        let once = |secs: f32| (secs..secs + TICK.as_secs_f32()).contains(&at);
        if once(1.0) {
            let near = [(2, 0.0, 5.0, 0.0), (3, 0.0, -7.0, 0.0), (4, 0.0, 0.0, 7.0)];
            put(&mut t, [(1, 15.0, 0.0, 0.0), near[0], near[1], near[2]]);
        }
        if once(4.0) {
            put(
                &mut t,
                [(1, 21.0, 0.0, 0.0), bob_away, carol_away, dave_away],
            );
        }
        if once(2.0) || once(5.2) {
            shots.push(shoot(&mut t, if at < 4.0 { 15.0 } else { 21.0 }, now));
        }
    }
    assert_eq!(shots, [(before / 10.0).floor(), before], "{before}");
    let hurt: Vec<(f32, EntityId, f64)> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::PlayerHurt { victim, amount, .. } if *at < 5.0 => {
                Some((*at, *victim, *amount))
            }
            _ => None,
        })
        .collect();
    let mut victims: Vec<(EntityId, f64)> = (hurt.iter())
        .map(|&(at, victim, amount)| {
            let late = at - 3.0;
            assert!((-1e-3..=TICK.as_secs_f32()).contains(&late), "{at}");
            (victim, amount)
        })
        .collect();
    victims.sort_by_key(|(victim, _)| *victim);
    let mut expected = vec![(bob, 35.0), (dave, 35.0)];
    expected.sort_by_key(|(victim, _)| *victim);
    assert_eq!(victims, expected, "{hurt:?}");
    for player in [bob, dave] {
        let pulsed = seen.iter().filter(|(_, event)| {
            matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == player && prefab.ends_with("porcupine_damage"))
        });
        assert_eq!(pulsed.count(), 1);
    }
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S3b): a Spike Walker at 60 %
/// in an adventure world, only its Spikebots (5) and left stomp (1) left to draw and a made-up
/// stat 24 of 0.5, Alice 15 blocks before it, past the stomp's gate. It bears the 4 Spikebots
/// first, at its abdomen posed at the use's begin, owned by it, tagged `nokillcredit`, born as the
/// roster's mob of the world's zone level (0 in this flat world) and then at a fifth of that
/// health. Alice steps to 6 blocks: its stomp follows at the use's end, its `instant`'s
/// `interruptible`. The Spikebots run at her at 1.5 × their speed and never use an ability; a
/// touch takes 5.5 % of her most, every 0.75 s, from the upright capsule r 0.66, 2 long, of their
/// file. Killing one gives no experience; the others go 60 s after their birth.
#[test]
fn a_titans_spikebots_chase_hurt_by_touch_give_no_experience_and_go_at_60_s() {
    use std::sync::Arc;
    use trove_content::tables::{EffectDetail, MeleeShape};
    use trove_world::combat::{CombatStats, PHYSICAL_DAMAGE};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let seed = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), seed)
        .unwrap();
    let most = t.registry.player_health(SessionId(1)).unwrap().max;
    let (_, mut seed) = (content.titan_seed(1, trove_world::tower::Difficulty::Normal)).unwrap();
    seed.health = Some(seed.max_health * 0.6);
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    (stats[PHYSICAL_DAMAGE], stats[24]) = (0.0, 0.5);
    seed.stats = CombatStats::from_values(stats);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for index in [0, 2, 3, 4, 6, 7] {
        plan.sequences[index].weight = 0;
    }
    seed.plan = Some(Arc::new(plan));
    let start = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap();
    let titan = &spawned.mobs[0];
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let step = |t: &mut Harness, ahead: f32| {
        let at = Position::new(x + ahead * sin, y, z + ahead * cos);
        let moved = (t.registry).move_player(SessionId(1), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    };
    step(&mut t, 15.0);
    // Every event, at seconds from its Spikebots' birth; at 3 s Alice's shot across her feet.
    let (mut now, mut seen, mut summoned, mut struck) = (start, Vec::new(), None, Vec::new());
    while summoned.is_none_or(|from| now - from < Duration::from_millis(60_040)) {
        assert!(now - start < Duration::from_secs(70), "no Spikebots");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let bears = |event: &WorldEvent| matches!(event, WorldEvent::MobAttack { slot: 3, .. });
        if summoned.is_none() && events.iter().any(bears) {
            summoned = Some(now);
        }
        let at = summoned.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
        let once = |secs: f32| (secs..secs + TICK.as_secs_f32()).contains(&at);
        if once(0.5) {
            step(&mut t, 6.0);
        }
        if once(3.0) {
            let (x, z) = (x + 6.0 * sin, z + 6.0 * cos);
            let origin = [x + 2.0 * cos, y + 1.0, z - 2.0 * sin];
            let direction = [-2.0 * cos, -0.5, 2.0 * sin];
            let blow = trove_content::tables::DamageInfo {
                flat: 1_000_000_000,
                damage_type: 0,
                ..trove_content::tables::DamageInfo::DEFAULT
            };
            let shot = Strike::Shot { origin, direction };
            let struck_now = (t.registry).strike(SessionId(1), shot, Some(&blow), now, &|_| true);
            struck = to(&struck_now.unwrap().events, 1);
        }
    }
    let creature = "npc/shadowtitan/spikewalker";
    let instant = content.keys.get(creature, "instant").unwrap();
    let stomped = seen.iter().find_map(|(at, event)| match event {
        WorldEvent::MobAttack { slot: 1, .. } if *at >= 0.0 => Some(*at),
        _ => None,
    });
    let late = stomped.unwrap() - instant.first("interruptible").unwrap();
    assert!((-1e-3..=TICK.as_secs_f32()).contains(&late), "{late}");
    // The four, at the abdomen as it is posed at the begin, in the Titan's frame.
    let bots: Vec<&MobView> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::MobSpawned(view) if *at == 0.0 => Some(view),
            _ => None,
        })
        .collect();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let [fx, _, fz] = (instant.pose("abdomen_lid_JNT", 0.0).unwrap().position).map(|a| a * scale);
    let abdomen = [x + fx * cos + fz * sin, z - fx * sin + fz * cos];
    let kind = (content.data).by_prefab("npc/shadowtitan/spikewalker_minion_spikebot");
    // The world's zone level: 0 off an adventure ground, as this flat world is.
    let born = content.mob_seed(kind.unwrap(), 0, trove_world::mobs::MobRank::Normal);
    let fifth = |bot: &MobView, event: &WorldEvent| {
        let WorldEvent::MobHealth { mob, health } = event else {
            return false;
        };
        *mob == bot.entity && (health / born.max_health - 0.2).abs() < 1e-6
    };
    assert_eq!(bots.len(), 4);
    for bot in &bots {
        let owned = bot.kind == "spikebot" && bot.owner == Some(titan.entity);
        let off = (bot.position[0] - abdomen[0]).hypot(bot.position[2] - abdomen[1]);
        let tagged = bot.tags.iter().any(|tag| tag == "nokillcredit");
        let fifth = seen.iter().any(|(_, event)| fifth(bot, event));
        assert!(owned && tagged && off < 1e-3 && bot.max_health == born.max_health && fifth);
    }
    // Their chase from Alice's step to the shot, and their touches.
    let ids: Vec<EntityId> = bots.iter().map(|bot| bot.entity).collect();
    let (mut touches, run) = (Vec::new(), bots[0].speed * 0.1 * 1.5);
    for (at, event) in &seen {
        match event {
            WorldEvent::MobMoved { mob, velocity, .. }
                if ids.contains(mob) && (0.6..3.0).contains(at) =>
            {
                let speed = velocity[0].hypot(velocity[2]);
                assert!(speed == 0.0 || (speed - run).abs() < 1e-3, "{speed}");
            }
            WorldEvent::PlayerHurt {
                attacker, amount, ..
            } if ids.contains(attacker) => {
                touches.push((*at, *attacker, *amount));
            }
            WorldEvent::MobAttack { mob, .. } => assert!(!ids.contains(mob), "{at}"),
            _ => {}
        }
    }
    let by = |bot| touches.iter().filter(move |touch| touch.1 == bot).take(2);
    let mut pairs = ids.iter().map(|&bot| by(bot).collect::<Vec<_>>());
    let pair = pairs.find(|pair| pair.len() == 2).unwrap();
    let gap = pair[1].0 - pair[0].0;
    // Whole points of health, as every hit takes.
    let share = pair.iter().all(|hit| (hit.2 - 0.055 * most).abs() < 1.0);
    let period = (gap - 0.75).abs() <= TICK.as_secs_f32();
    assert!(period && share, "{pair:?}");
    // The touch's aura as its file holds it (the dump's line of it is cut short).
    let bot = "npc/shadowtitan/spikewalker_minion_spikebot";
    let mut details = content.prefabs.get(bot).unwrap().inline_details();
    let aura = details.find_map(|detail| match detail {
        EffectDetail::Pulse(pulse) => Some((pulse.shape, pulse.period)),
        _ => None,
    });
    let upright = MeleeShape::Upright {
        radius: 0.66,
        length: 2.0,
    };
    assert_eq!(aura, Some((Some(upright), 0.75)));
    let killed = struck.iter().find_map(|event| match event {
        WorldEvent::MobHit { mob, died, .. } if *died && ids.contains(mob) => Some(*mob),
        _ => None,
    });
    let gained = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    assert!(killed.is_some() && !struck.iter().any(gained), "{struck:?}");
    let removed: Vec<f32> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::MobRemoved { mob, .. } if Some(*mob) != killed => Some(*at),
            _ => None,
        })
        .collect();
    let at_60 = |at: &f32| (60.0..=60.0 + TICK.as_secs_f32()).contains(at);
    let three = removed.len() == 3;
    assert!(three && removed.iter().all(at_60), "{removed:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S4): a Spike Walker at 45 %
/// in an adventure world, only its big curl and roll (7) left to draw, a made-up PhysicalDamage of
/// 8, Alice 18 blocks before it. Its big curl's pulse takes Bob, 12 blocks aside from 1 s, once,
/// 3 s in, for 5 × 8. At the curl's end, 5 s in, it rolls along its facing at its `charge_cycle`'s
/// root motion times its 0x2E f4 for the roll's 2 s, not turning to Alice, who steps aside; its
/// pulse takes Bob, 6.5 blocks ahead in its way from 4 s, once, 1.05 s in, for 5.5 × 8. Each
/// `charge_flop` spawns its spike effect at the back right foot riding within its box, and where
/// that foot is down spikes are laid. A second, a wall 5.5 blocks before its middle, stops with
/// its box at the wall and moves no more in its roll. Every sequence of it is on the engine.
#[test]
fn a_titans_roll_goes_straight_by_its_root_motion_hits_lays_spikes_and_stops_at_a_wall() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, PHYSICAL_DAMAGE};
    use trove_world::{Block, BlockPos};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let spikes = content.blocks.item_block("placeable/block/gameplay/spikes");
    let spikes = Block::Palette(spikes.unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [_, bob] = [(1, "Alice"), (2, "Bob")].map(|(session, name)| {
        let seed = PlayerSeed::new(t.account(name));
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        crate::common::joined_entity(&joined.unwrap(), session)
    });
    let (_, mut seed) = (content.titan_seed(1, trove_world::tower::Difficulty::Normal)).unwrap();
    seed.health = Some(seed.max_health * 0.45);
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    stats[PHYSICAL_DAMAGE] = 8.0;
    seed.stats = CombatStats::from_values(stats);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    let moves = || plan.sequences.iter().flat_map(|s| &s.moves);
    assert!(moves().all(|mv| mv.engine), "every sequence on the engine");
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 7);
    }
    seed.plan = Some(Arc::new(plan));
    let creature = "npc/shadowtitan/spikewalker";
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let ([w, _, d], tick) = (seed.bounds, TICK.as_secs_f32());
    let cycle = &content.keys.get(creature, "charge_cycle").unwrap().clips[0];
    let speed = cycle.drift[0].hypot(cycle.drift[1]) / cycle.duration * scale;
    let (ground, still, mut now) = (crate::common::SURFACE, Rotation::default(), Instant::now());
    // One fight, a wall before it or not: the Titan, and every event at seconds from its big curl.
    let mut fight = |t: &mut Harness, walled: bool| {
        let feet = Position::new(0.5, ground as f32 + 1.0, 0.5);
        (t.registry.move_player(SessionId(1), feet, still, [0.0; 3])).unwrap();
        let spawned = t.registry.spawn_mobs(SessionId(1), seed.clone(), 1, now);
        let titan = spawned.unwrap().mobs[0].clone();
        let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
        let place =
            |ahead: f32, aside: f32| [x + ahead * sin + aside * cos, z + ahead * cos - aside * sin];
        let put = |t: &mut Harness, session: u64, ahead: f32, aside: f32| {
            let [px, pz] = place(ahead, aside);
            let moved = t.registry.move_player(
                SessionId(session),
                Position::new(px, y, pz),
                still,
                [0.0; 3],
            );
            moved.unwrap();
        };
        for aside in (-8..=8).filter(|_| walled) {
            let [bx, bz] = place(6.0, aside as f32).map(|axis| axis.floor() as i32);
            let rock = t.instance(world).block_at(BlockPos::new(bx, ground, bz));
            for up in 1..=3 {
                t.edit(1, BlockPos::new(bx, ground + up, bz), rock).unwrap();
            }
        }
        put(t, 1, 18.0, 0.0);
        put(t, 2, 0.0, -40.0);
        let (start, mut curled, mut seen) = (now, None::<Instant>, Vec::new());
        while curled.is_none_or(|from| now - from < Duration::from_millis(7_500)) {
            assert!(now - start < Duration::from_secs(20), "no big curl");
            now += TICK;
            let events = to(&t.registry.tick(now), 1);
            let curls = |event: &WorldEvent| matches!(event, WorldEvent::MobAttack { slot: 5, .. });
            if curled.is_none() && events.iter().any(curls) {
                curled = Some(now);
            }
            let at = curled.map_or(-1.0, |from| (now - from).as_secs_f32());
            seen.extend(events.into_iter().map(|event| (at, event)));
            let once = |secs: f32| (secs..secs + tick).contains(&at) && !walled;
            if once(1.0) {
                put(t, 2, 0.0, 12.0);
            }
            if once(4.0) {
                put(t, 2, 6.5, 0.0);
            }
            if once(5.2) {
                put(t, 1, 8.0, 10.0);
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        (titan, seen)
    };
    // Its roll's start, and its course as told from then: (seconds, place, yaw, velocity).
    let course = |titan: &MobView, seen: &[(f32, WorldEvent)]| {
        let rolled = seen.iter().find_map(|(at, event)| match event {
            WorldEvent::MobAttack { mob, slot: 6, .. } if *mob == titan.entity => Some(*at),
            _ => None,
        });
        let rolled = rolled.unwrap();
        let told = (seen.iter()).filter(|(at, _)| (rolled..rolled + 2.0 + 2.0 * tick).contains(at));
        let told = told.filter_map(|(at, event)| match *event {
            WorldEvent::MobMoved {
                mob,
                position,
                yaw,
                velocity,
                ..
            } if mob == titan.entity => Some((*at, Some(position), Some(yaw), velocity)),
            WorldEvent::MobPosition {
                mob,
                position,
                yaw,
                velocity,
            } if mob == titan.entity => Some((*at, Some(position), Some(yaw), velocity)),
            WorldEvent::MobVelocity { mob, velocity } if mob == titan.entity => {
                Some((*at, None, None, velocity))
            }
            WorldEvent::MobTurned { mob, yaw } if mob == titan.entity => {
                Some((*at, None, Some(yaw), [f32::NAN; 3]))
            }
            _ => None,
        });
        (rolled, told.collect::<Vec<_>>())
    };
    let (titan, seen) = fight(&mut t, false);
    let (rolled, told) = course(&titan, &seen);
    assert!((rolled - 5.0).abs() <= tick, "{rolled}");
    let hurt: Vec<(f32, EntityId, f64)> = (seen.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } if *attacker == titan.entity && *at >= 0.0 => Some((*at, *victim, *amount)),
            _ => None,
        })
        .collect();
    let late = |at: f32, due: f32| (-1e-3..=tick).contains(&(at - due));
    let [(curl, on_curl, curl_hit), (rolls, on_roll, roll_hit)] = hurt[..] else {
        panic!("{hurt:?}")
    };
    assert!(late(curl, 3.0) && late(rolls, rolled + 1.05), "{hurt:?}");
    assert_eq!(
        (on_curl, curl_hit, on_roll, roll_hit),
        (bob, 40.0, bob, 44.0)
    );
    // It sets off along its facing at the root speed, its yaw held, and stops 2 s on.
    let [
        (0.0, Some(from), Some(yaw), velocity),
        ..,
        (stopped, Some(to), _, [0.0, 0.0, 0.0]),
    ] = told
        .iter()
        .map(|&(at, p, y, v)| (at - rolled, p, y, v))
        .collect::<Vec<_>>()[..]
    else {
        panic!("{told:?}")
    };
    let along = [speed * yaw.sin(), 0.0, speed * yaw.cos()];
    assert!(
        velocity
            .iter()
            .zip(along)
            .all(|(v, a)| (v - a).abs() < 1e-3),
        "{velocity:?}"
    );
    assert!(late(stopped, 2.0) && yaw == titan.yaw, "{told:?}");
    assert!(
        told.iter().all(|(_, _, y, _)| y.is_none_or(|y| y == yaw)),
        "{told:?}"
    );
    assert!(
        (distance(from, to) - speed * stopped).abs() < 1e-3,
        "{told:?}"
    );
    // Its back right foot's spike effects at each `charge_flop`, within its box as it rolls; the
    // block changes then are spikes laid round those of them on the ground.
    let flops: Vec<f32> = (cycle.keys.iter())
        .filter(|(_, key)| key == "charge_flop")
        .map(|(at, _)| *at)
        .collect();
    let window = (seen.iter()).filter(|(at, _)| (rolled..=rolled + stopped).contains(at));
    let (mut feet, mut laid) = (Vec::new(), Vec::new());
    for (at, event) in window {
        match event {
            WorldEvent::AbilityEntitySpawned(view)
                if view.prefab.ends_with("spikefootstep_effect") =>
            {
                feet.push((at - rolled, view.position));
            }
            WorldEvent::BlocksChanged(changed) => laid.extend(changed.iter().cloned()),
            _ => {}
        }
    }
    assert_eq!(feet.len(), 2 * flops.len(), "{feet:?}");
    for (k, &(at, [fx, _, fz])) in feet.iter().enumerate() {
        let due = flops[k % flops.len()] + (k / flops.len()) as f32 * cycle.duration;
        let (cx, cz) = (from[0] + velocity[0] * at, from[2] + velocity[2] * at);
        let within = (fx - cx).abs() <= w / 2.0 && (fz - cz).abs() <= d / 2.0;
        assert!(late(at, due) && within, "{feet:?}");
    }
    let near = |pos: BlockPos| {
        let (px, pz) = (pos.x as f32 + 0.5, pos.z as f32 + 0.5);
        feet.iter()
            .any(|(_, [fx, _, fz])| (px - fx).hypot(pz - fz) < 1.5)
    };
    let spiked = laid
        .iter()
        .all(|change| change.block == spikes && near(change.pos));
    assert!(!laid.is_empty() && spiked, "{laid:?}");
    // Walled: it stops where its box meets the wall's face, and moves no more until 2 s on.
    let (titan, seen) = fight(&mut t, true);
    let (rolled, told) = course(&titan, &seen);
    let [
        (set_off, .., going),
        (halted, _, _, [0.0, 0.0, 0.0]),
        ..,
        (stopped, Some(stood), _, [0.0, 0.0, 0.0]),
    ] = told[..]
    else {
        panic!("{told:?}")
    };
    let still_after = told
        .iter()
        .filter(|(at, ..)| *at > halted)
        .all(|(.., v)| *v == [0.0; 3]);
    assert!(set_off == rolled && going != [0.0; 3] && halted < rolled + 2.0 && still_after);
    assert!(late(stopped - rolled, 2.0), "{told:?}");
    let (sin, cos) = titan.yaw.sin_cos();
    let half = sin.abs() * w / 2.0 + cos.abs() * d / 2.0;
    let gone = distance(titan.position, stood);
    assert!((gone - (5.5 - half)).abs() < 0.05, "{gone} {half}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step K): a mob's hit on a player who
/// lives on pushes it away from the mob by the exe's formula. A Spike Walker left with its left
/// stomp alone (f10 0, f14 1: a strength of 1) pushes Bob, 3 blocks out from where its left front
/// foot lands, 5 blocks a second along the ground away from it and 1.65 up. A fae's swing
/// (`basic_attack_melee`: f10 1, f14 0) pushes Carol, who has no Stability, at a strength of 15 ×
/// the share of her most it took, within 0.75 and 1.25: 5 × that out, away from the fae, 1.65 × up.
#[test]
fn a_mobs_hit_pushes_its_player_away_by_its_knockback() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, PHYSICAL_DAMAGE};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [_, bob, carol] = [(1, "Alice"), (2, "Bob"), (3, "Carol")].map(|(session, name)| {
        let seed = PlayerSeed::new(t.account(name));
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        crate::common::joined_entity(&joined.unwrap(), session)
    });
    let (_, mut seed) = (content.titan_seed(1, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    stats[PHYSICAL_DAMAGE] = 7.0;
    seed.stats = CombatStats::from_values(stats);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    assert_eq!(plan.sequences[1].moves[0].slot, 1, "the left stomp");
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 1);
    }
    seed.plan = Some(Arc::new(plan));
    let mut now = Instant::now();
    let titan = t
        .registry
        .spawn_mobs(SessionId(1), seed, 1, now)
        .unwrap()
        .mobs[0]
        .clone();
    // Alice its target at its front, Bob out from its left front foot at the stomp's hit (as in
    // W5b's test), Carol behind it.
    let creature = "npc/shadowtitan/spikewalker";
    let path = (content.swings)
        .get(creature, "abilities/npc/shadowtitan/spikewalker_melee_left")
        .unwrap();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let [fx, _, fz] = (path.at(path.hits().next().unwrap()).unwrap().position).map(|a| a * scale);
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let place = |across: f32, ahead: f32| {
        let (px, pz) = (across * cos + ahead * sin, ahead * cos - across * sin);
        Position::new(x + px, y, z + pz)
    };
    let out = 1.0 + 3.0 / fx.hypot(fz);
    let (at_bob, at_carol) = (place(fx * out, fz * out), place(0.0, -40.0));
    let still = Rotation::default();
    for (session, at) in [(1, place(0.0, 3.0)), (2, at_bob), (3, at_carol)] {
        let moved = t
            .registry
            .move_player(SessionId(session), at, still, [0.0; 3]);
        moved.unwrap();
    }
    // The first hit of `mob` on `victim`: its push, what it took and what it left; and the unit
    // on the ground from `from` to `to`.
    let first_hit = |t: &mut Harness, mob, victim, now: &mut Instant| {
        let until = *now + Duration::from_secs(60);
        loop {
            assert!(*now < until, "no hit");
            *now += TICK;
            let hit = to(&t.registry.tick(*now), 1)
                .into_iter()
                .find_map(|e| match e {
                    WorldEvent::PlayerHurt {
                        victim: hurt,
                        attacker,
                        push,
                        amount,
                        health_after,
                        ..
                    } if (hurt, attacker) == (victim, mob) => Some((push, amount, health_after)),
                    _ => None,
                });
            if let Some(hit) = hit {
                return hit;
            }
        }
    };
    let away = |from: [f32; 3], to: Position| {
        let (dx, dz) = (to.x - from[0], to.z - from[2]);
        (dx / dx.hypot(dz), dz / dx.hypot(dz))
    };
    let (nx, nz) = away(titan.position, at_bob);
    let (Some([px, py, pz]), ..) = first_hit(&mut t, titan.entity, bob, &mut now) else {
        panic!("no push")
    };
    let pushed = [(px - 5.0 * nx).abs(), py - 1.65, (pz - 5.0 * nz).abs()];
    assert!(pushed.iter().all(|off| off.abs() < 1e-4), "{px} {py} {pz}");
    // A roster mob's swing, with its ability's knockback, Carol alone near it.
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    for session in [1, 2] {
        let far = Position::new(x + 80.0, y, z);
        let moved = t
            .registry
            .move_player(SessionId(session), far, still, [0.0; 3]);
        moved.unwrap();
    }
    let kind = (content.data).by_prefab("npc/fae_shadow_mwarrior").unwrap();
    let fae = content.mob_seed(kind, 1, trove_world::mobs::MobRank::Normal);
    let fae = t.registry.spawn_mobs(SessionId(3), fae, 1, now);
    let fae = fae.unwrap().mobs[0].clone();
    let (Some([px, py, pz]), taken, left) = first_hit(&mut t, fae.entity, carol, &mut now) else {
        panic!("no push")
    };
    // Her first hit, so she had her most before it.
    #[allow(clippy::cast_possible_truncation)]
    let strength = (15.0 * taken / (taken + left)).clamp(0.75, 1.25) as f32;
    let (out, (nx, nz)) = (px.hypot(pz), away(fae.position, at_carol));
    assert!((out - 5.0 * strength).abs() < 1e-4, "{out} {strength}");
    assert!((py - 1.65 * strength).abs() < 1e-4, "{py} {strength}");
    assert!((px * nx + pz * nz) / out > 0.9, "away from the fae");
}

/// Install-gated (`TROVE_INSTALL`), events only (the Shadow Titans review fix, C10 and C21): a
/// Dreadnought that draws nothing, Alice standing 1.5 blocks before it, inside its 0xDE f0 of 2,
/// edges away from her at its 0x56 f13 of its chase speed, still facing her. A Spike Walker
/// tagged `norotate`, Alice running round it 15 blocks out, curls and keeps its birth yaw for
/// 10 s, past its curl's chain.
#[test]
fn a_titan_backs_off_facing_its_target_and_one_of_norotate_never_turns() {
    use std::sync::Arc;
    use trove_world::mobs::{angle_between, yaw_to};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let still = Rotation::default();
    // Alice `away` blocks from `at` at the bearing `angle`, running round it at `speed`.
    let put = |t: &mut Harness, [x, y, z]: [f32; 3], away: f32, angle: f32, speed: f32| {
        let at = Position::new(x + away * angle.sin(), y, z + away * angle.cos());
        let way = [speed * angle.cos(), 0.0, -speed * angle.sin()];
        (t.registry)
            .move_player(SessionId(1), at, still, way)
            .unwrap();
    };
    // The Titan of `floor`, whose hits deal nothing and which draws nothing but where it
    // `draws`, tagged `tags`, Alice `away` blocks before it.
    let titan = |t: &mut Harness, floor: usize, (draws, tags): (bool, &[&str]), away: f32, now| {
        put(t, [1.5, 32.0, -0.5], 0.0, 0.0, 0.0);
        let (_, mut seed) =
            (content.titan_seed(floor, trove_world::tower::Difficulty::Normal)).unwrap();
        (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        stats[trove_world::combat::PHYSICAL_DAMAGE] = 0.0;
        seed.stats = trove_world::combat::CombatStats::from_values(stats);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for sequence in plan.sequences.iter_mut().filter(|_| !draws) {
            sequence.weight = 0;
        }
        seed.plan = Some(Arc::new(plan));
        seed.tags.extend(tags.iter().map(|tag| (*tag).to_owned()));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        put(t, spawned.mobs[0].position, away, spawned.mobs[0].yaw, 0.0);
        spawned.mobs[0].clone()
    };
    let (born, tick) = (Instant::now(), TICK.as_secs_f32());
    let mut now = born;
    let dreadnought = titan(&mut t, 5, (false, &[]), 1.5, now);
    let [x, y, z] = dreadnought.position;
    let her = [
        x + 1.5 * dreadnought.yaw.sin(),
        y,
        z + 1.5 * dreadnought.yaw.cos(),
    ];
    let mut backing = None;
    while backing.is_none() {
        assert!(now - born < Duration::from_secs(5), "no back-off");
        now += TICK;
        backing = to(&t.registry.tick(now), 1)
            .into_iter()
            .find_map(|event| match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    yaw,
                    velocity,
                    ..
                } if mob == dreadnought.entity && velocity != [0.0; 3] => {
                    Some((position, yaw, velocity))
                }
                _ => None,
            });
    }
    let (from, yaw, [vx, _, vz]) = backing.unwrap();
    let share = content.prefabs.get("npc/shadowtitan/dreadnought");
    let back = dreadnought.speed * 0.1 * share.and_then(|p| p.back_pace).unwrap();
    assert!((vx.hypot(vz) - back).abs() < 1e-3, "{vx} {vz} {back}");
    assert!(
        vx * (her[0] - from[0]) + vz * (her[2] - from[2]) < 0.0,
        "away from her"
    );
    assert!(angle_between(yaw, yaw_to(from, her)) < 1e-3, "{yaw}");
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    let fixed = titan(&mut t, 1, (true, &["norotate"]), 15.0, now);
    let (start, mut angle, mut yaws, mut curled) = (now, fixed.yaw, Vec::new(), None);
    while now - start < Duration::from_secs(10) {
        angle += 0.3 * tick;
        put(&mut t, fixed.position, 15.0, angle, 4.5);
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved { mob, yaw, .. }
                | WorldEvent::MobPosition { mob, yaw, .. }
                | WorldEvent::MobTurned { mob, yaw }
                    if mob == fixed.entity =>
                {
                    yaws.push(yaw);
                }
                WorldEvent::MobAttack { mob, slot: 4, .. } if mob == fixed.entity => {
                    curled = curled.or(Some((now - start).as_secs_f32()));
                }
                _ => {}
            }
        }
    }
    assert!(curled.is_some_and(|at| at < 3.0), "{curled:?}");
    assert!(yaws.iter().all(|yaw| *yaw == fixed.yaw), "{yaws:?}");
}

/// Install-gated (`TROVE_INSTALL`), content only (the Shadow Titans review fix, C7, C9, C23 and
/// the roster's spawns): the Hydrakken's bite, whose state the data names in another case than
/// its set, has its swing, its hit at 0.533 s. A Titan's sequence is on the engine only where the
/// keys its uses' states fire run whole and its zone spawns bear a mob of the roster: the
/// Daughter's 13 to 15 are not, nor the Prophet's eye shake, whose eyes the roster lacks; her
/// sheathe (3) and the Spike Walker's stomps and Spikebots are. The eye shake's spawn is ready
/// while the eye's shot is not, and the dino tamer's summon stays unready.
#[test]
fn a_titans_sequence_runs_on_the_engine_only_whole() {
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    let bite = content.swings.get(
        "npc/shadowtitan/hydra",
        "abilities/npc/shadowtitan/hydra_bite_cc",
    );
    let hit = bite.and_then(|bite| bite.hits().next());
    assert!(hit.is_some_and(|hit| (hit - 0.533).abs() < 1e-3), "{hit:?}");
    // Whether each sequence of the Titan of `floor` is on the engine.
    let engine = |floor: usize| -> Vec<bool> {
        let (_, seed) = content
            .titan_seed(floor, trove_world::tower::Difficulty::Normal)
            .unwrap();
        let sequences = &seed.plan.as_ref().unwrap().sequences;
        let on =
            |sequence: &trove_world::mobs::BossSequence| sequence.moves.iter().all(|mv| mv.engine);
        sequences.iter().map(on).collect()
    };
    let (walker, prophet, luna) = (engine(1), engine(2), engine(6));
    assert!(walker[1] && walker[2] && walker[5], "{walker:?}");
    assert!(!prophet[0], "{prophet:?}");
    assert!(luna[3] && !luna[13] && !luna[14] && !luna[15], "{luna:?}");
    let ready = |path: &str| {
        let path = format!("abilities/{path}");
        trove_content::tables::Readiness::of_chain(&path, &content.prefabs).chain_ready()
    };
    assert!(ready("npc/shadowtitan/prophet_eyeshake_eye_spawn"));
    let shot = "abilities/npc/shadowtitan/prophet_floateye_shoot";
    assert!(!trove_content::tables::Readiness::of_brain_use(shot, &content.prefabs).chain_ready());
    assert!(!ready("dinotamer/meat_summon_effect_spawnnpc_dps"));
}
