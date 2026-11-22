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
    let (offsets, combat, ai) = (&tuning().admin_spawn.offsets, &tuning().combat, tuning().ai);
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
                velocity: [0.0; 3],
                max_health: HEALTH,
                health: HEALTH,
                mods: Vec::new(),
                slots: Vec::new(),
                speed: tuning().ai.speed,
                told: Vec::new(),
                tags: Vec::new(),
                name: None,
                level: None,
                owner: None,
                from: None,
                ai_flags: 0,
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
        [EntityId(3), EntityId(5)].map(|mob| WorldEvent::MobActivated {
            mob,
            fighting: false,
        })
    );

    // Carol comes later: per mob its birth and its activation, nothing more while the mobs are
    // where and as they were born.
    t.join(3, carol);
    let shown = t.registry.show_mobs(SessionId(3), now).unwrap();
    assert_eq!(
        to(&shown, 3),
        [
            WorldEvent::MobSpawned(expected[0].clone()),
            WorldEvent::MobActivated {
                mob: EntityId(3),
                fighting: false,
            },
            WorldEvent::MobSpawned(expected[1].clone()),
            WorldEvent::MobActivated {
                mob: EntityId(5),
                fighting: false,
            },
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
/// or for a Titan its compound (Shadow Titans step WP2a), and the class bullets' 0xAE f7, f10 and
/// f14 hold the census's (docs/abilities-plan.md step 6b).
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
    let bodies: Vec<_> = kinds
        .values()
        .filter_map(|kind| kind.body.as_ref())
        .collect();
    // Every mob, the five Titans of 8 to 28 shapes, the 8 piñatas and the 9 Bobble Pods too.
    let compound = bodies.iter().filter(|body| body.is_compound()).count();
    assert_eq!((bodies.len(), compound, kinds.len()), (94, 5, 94));
    assert!(
        bodies
            .iter()
            .all(|body| (body.mask, body.group) == (208, 4))
    );
    // The glitches step ML4: every roster brain walks to its target (0x56 f22) from its own cell
    // and falls to the ground. The loaded brains counted: of f22, those of no gravity, and by
    // class those that, born a minion, never walk and stand on the first block below their spawn.
    let brains = || (content.prefabs.iter()).filter(|p| p.behaviour.is_some());
    let walk = || brains().filter(|p| p.walks_to);
    let floating = walk().filter(|p| p.gravity == Some(0.0)).count();
    let mut still = std::collections::BTreeMap::<String, usize>::new();
    for behaviour in walk().filter_map(|p| p.behaviour.as_ref()) {
        if !behaviour.walks() {
            *still.entry(behaviour.class.to_lowercase()).or_default() += 1;
        }
    }
    let line = brains().filter(|p| !p.walks_to && p.sees_to).count();
    let (all, walk) = (brains().count(), walk().count());
    eprintln!(
        "brains {all}: f22 {walk}, of no gravity {floating}, standing {still:?}; f23 alone {line}"
    );
    assert!(
        kinds
            .values()
            .all(|kind| kind.prefab.walks_to && kind.gravity != 0.0)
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
    // The ice mage's two and the bow's five, among the class shooters' 37, the neon ninja's six
    // shuriken tiers on its list since its step NN6.
    assert_eq!((unturned_bullets, bullets), (7, 37));
}

/// Install-gated (`TROVE_INSTALL`), slots and times only (Shadow Titans step W2): the Spike
/// Walker draws its sequences by its health, their gates and its timer. With a player at the front
/// of its box, at full health 1,000 draws 2 s apart, 6 s after a curl, give only its stomps and
/// its curl, about 2 : 2 : 1; at 45 % the big curl comes and the curl never; at 35 % its right,
/// left, stamp combo goes out each use at the end of the one before. A player 15 blocks off, past
/// the stomps' r 10 but within the curl's r 20, draws the curl. The stomps' gate stands at its right front foot,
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
    // But 6 s after a curl: its use lasts its s1 f0, 5 s (S2a), and its timer, due twice in it,
    // comes due a third time (Shadow Titans B2).
    let gap = |slot| if slot == 4 { 6.0 } else { 2.0 };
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

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans steps W5b and B1): a Hard Spike
/// Walker at 80 % in an adventure world, its target Alice 3 blocks before it. Its birth tells its
/// Hard numbers (OBSERVED 103-463 capture 2026-11-14): MaxHealth 209,925,000, PhysicalDamage 12 and
/// stat 12 907.5. Its left stomp's `hit` takes Bob, 3 blocks out from where its left front foot
/// lands (posed at the hit, times its 0x2E f4), once, for 1 × its PhysicalDamage × its stat 12,
/// 10,890 (OBSERVED: the stomps' amounts), in a mob's hit form, and leaves Carol, 6 blocks out, as
/// she is (she would stand 2 blocks from an unscaled foot). Its stamp takes 10 off the ground in
/// its window.
#[test]
fn a_titans_stomps_and_stamp_hit_on_the_engine_where_their_bones_land() {
    use std::sync::Arc;
    use trove_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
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
        let seed = PlayerSeed::new(t.account(name)).with_max_health(1e9);
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        players.push(crate::common::joined_entity(&joined.unwrap(), session));
    }
    let [_, bob, carol] = players[..] else {
        unreachable!()
    };
    let (_, mut seed) = content
        .titan_seed(1, trove_world::tower::Difficulty::Hard)
        .unwrap();
    seed.health = Some(seed.max_health * 0.8);
    (seed.swing.health_share, seed.swing.factor) = (0.0, 0.0);
    let start = Instant::now();
    let titan = t
        .registry
        .spawn_mobs(SessionId(1), seed, 1, start)
        .unwrap()
        .mobs[0]
        .clone();
    let told = |stat| {
        titan
            .told
            .iter()
            .find(|(at, _)| *at == stat)
            .map(|(_, v)| *v)
    };
    assert_eq!(titan.max_health, 209_925_000.0);
    assert_eq!(told(PHYSICAL_DAMAGE), Some(12.0));
    assert_eq!(told(OUTGOING_DAMAGE), Some(907.5));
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
    assert_eq!(on_bob[0].2, 10_890.0);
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

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans steps S1a and T1): a Spike Walker
/// that walks at Alice, kept 21 blocks ahead, spawns `spikefootstep_effect` at its right front,
/// left back, left front and right back foot, at its walk's keys at 0.6 × its 6.8 blocks a second
/// from its set-off: a pair every 0.327 s, each where the capture had it, the foot's rest pose,
/// and each gone 2 s later (its spawner's f8). At 80 %, Alice circling it 3 blocks out, its
/// stamp's yaw follows her until 0.3 s, holds until 3.333 s, and follows again. The Prophet's tear
/// spawn, which launches its tears, is engine-ready (step WP4).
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
    assert!(ready("prophet_crying_projectile_spawn"));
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
    // Each foot's key in its walk, its side (+ its left) and how far ahead of the Titan's middle
    // it stood (OBSERVED 103-463 capture 2026-11-14: ±3.29 aside, 0.20 or −1.11 ahead).
    let feet = [
        (0.5, -1.0, 0.20),
        (0.667, 1.0, -1.11),
        (1.833, 1.0, 0.20),
        (2.0, -1.0, -1.11),
    ];
    let (rate, cycle) = (0.6 * 6.8, 2.667);
    assert!((vx.hypot(vz) - 6.8).abs() < 1e-3);
    assert!(steps.len() >= 2 * feet.len(), "{steps:?}");
    let pair = (steps[2].0 - steps[0].0).as_secs_f32();
    assert!((pair - 1.333 / rate).abs() <= TICK.as_secs_f32(), "{pair}");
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
    let feet = feet.iter().chain(&feet).enumerate();
    for ((at, [px, _, pz], _), (n, &(key, side, front))) in steps.into_iter().zip(feet) {
        let (secs, due) = (
            (at - off).as_secs_f32(),
            (key + cycle * (n / 4) as f32) / rate,
        );
        assert!(
            (-1e-3..=TICK.as_secs_f32()).contains(&(secs - due)),
            "{secs} {due}"
        );
        let (dx, dz) = (px - x - vx * secs, pz - z - vz * secs);
        let (across, ahead) = (dx * cos - dz * sin, dx * sin + dz * cos);
        let place = (across - 3.29 * side).abs() < 0.02 && (ahead - front).abs() < 0.02;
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
        stats[trove_world::combat::SPELL_DAMAGE] = 0.0;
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
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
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
    (stats[PHYSICAL_DAMAGE], stats[OUTGOING_DAMAGE]) = (7.0, 1.0);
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

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step S3b): a Spike Walker at 60 % in
/// an adventure world, only its Spikebots (5) and left stomp (1) left to draw and a made-up stat 24
/// of 0.5, tagged `norotate`, so that it never sets off, Alice 15 blocks before it, past the
/// stomp's gate. It bears the 4 Spikebots first, at its abdomen posed at the use's begin, owned by
/// it, tagged `nokillcredit`, born as the roster's mob of the Titan's level (Shadow Tower step T7B)
/// and then at a fifth of that health. Alice steps to 6 blocks: its stomp follows at its timer's
/// first due tick past the use's end, its `instant`'s `interruptible` (Shadow Titans B2). The
/// Spikebots run at her at 1.5 × their speed and never use an
/// ability; a touch takes 5.5 % of her most, every 0.75 s, from the upright capsule r 0.66, 2 long,
/// of their file. Killing one, by a shot across her feet once she stepped on to 12, past its legs,
/// gives no experience; the others go 60 s after their birth.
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
    seed.tags.push("norotate".to_owned());
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for index in [0, 2, 3, 4, 6, 7] {
        plan.sequences[index].weight = 0;
    }
    // Its draw timer: 0x56 f3 × stat 24.
    let period = plan.action * stats[24];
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
    // Every event, at seconds from its Spikebots' birth; at 3 s Alice steps on to 12, past the
    // reach of its legs, which shots meet, and at 4 s, the Spikebots with her, her shot goes across
    // her feet.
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
            step(&mut t, 12.0);
        }
        if once(4.0) {
            let (x, z) = (x + 12.0 * sin, z + 12.0 * cos);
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
    let end = instant.first("interruptible").unwrap();
    let late = stomped.unwrap() - (end / period).ceil() * period;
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
    let level = u8::try_from(titan.level.unwrap()).unwrap();
    let born = content.mob_seed(kind.unwrap(), level, trove_world::mobs::MobRank::Normal);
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

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans steps S4 and T1): a Spike Walker at
/// 45 % in an adventure world, only its big curl and roll (7) left to draw, a made-up
/// PhysicalDamage of 8, Alice 18 blocks before it. Its big curl's pulse takes Bob, 12 blocks aside
/// from 1 s, once, 3 s in, for 5 × 8. At the curl's end, 5 s in, it rolls along its facing at its
/// `charge_cycle`'s root motion, 12.5 blocks a second whatever its 0x2E f4, for the roll's 2 s,
/// about 24 blocks, not turning to Alice, who steps aside. Nothing of the roll is told but its
/// place, at its transform period and at its end. Its pulse takes Bob, 13 blocks ahead in its way
/// from 4 s, once, 1.05 s in, for 5.5 × 8. Each `charge_flop` spawns its spike effect at the back
/// right foot riding within its box, and where that foot is down spikes are laid. A second, a
/// wall 5.5 blocks before its middle, stops with its box at the wall, told where it stands at the
/// roll's end. Every sequence of it is on the engine.
#[test]
fn a_titans_roll_goes_straight_by_its_root_motion_hits_lays_spikes_and_stops_at_a_wall() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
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
    (stats[PHYSICAL_DAMAGE], stats[OUTGOING_DAMAGE]) = (8.0, 1.0);
    seed.stats = CombatStats::from_values(stats);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    let moves = || plan.sequences.iter().flat_map(|s| &s.moves);
    assert!(moves().all(|mv| mv.engine), "every sequence on the engine");
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 7);
    }
    seed.plan = Some(Arc::new(plan));
    let creature = "npc/shadowtitan/spikewalker";
    let ([w, _, d], tick) = (seed.bounds, TICK.as_secs_f32());
    let cycle = &content.keys.get(creature, "charge_cycle").unwrap().clips[0];
    let speed = cycle.drift[0].hypot(cycle.drift[1]) / cycle.duration;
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
                put(t, 2, 13.0, 0.0);
            }
            if once(5.2) {
                put(t, 1, 8.0, 10.0);
            }
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        (titan, seen)
    };
    // Its roll's start, where it stood then, its places told in its roll and its moves told then
    // (seconds, place), each place on to its roll's end.
    type Course = (f32, [f32; 3], Vec<(f32, [f32; 3])>, Vec<f32>);
    let course = |titan: &MobView, seen: &[(f32, WorldEvent)]| -> Course {
        let rolled = seen.iter().find_map(|(at, event)| match event {
            WorldEvent::MobAttack { mob, slot: 6, .. } if *mob == titan.entity => Some(*at),
            _ => None,
        });
        let rolled = rolled.unwrap();
        let (mut from, mut placed, mut moved) = (titan.position, Vec::new(), Vec::new());
        for (at, event) in seen
            .iter()
            .filter(|(at, _)| *at < rolled + 2.0 + 2.0 * tick)
        {
            match *event {
                WorldEvent::MobPlaced { mob, position } if mob == titan.entity => {
                    placed.push((*at - rolled, position));
                }
                WorldEvent::MobMoved { mob, position, .. }
                | WorldEvent::MobPosition { mob, position, .. }
                    if mob == titan.entity && *at < rolled =>
                {
                    from = position;
                }
                WorldEvent::MobMoved { mob, .. }
                | WorldEvent::MobPosition { mob, .. }
                | WorldEvent::MobVelocity { mob, .. }
                | WorldEvent::MobPushed { mob, .. }
                | WorldEvent::MobTurned { mob, .. }
                    if mob == titan.entity && *at >= rolled =>
                {
                    moved.push(*at - rolled);
                }
                _ => {}
            }
        }
        (rolled, from, placed, moved)
    };
    let (titan, seen) = fight(&mut t, false);
    let (rolled, from, placed, moved) = course(&titan, &seen);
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
    // Its move is not told; its place is, on its way along its facing at the root speed and where
    // it stops 2 s on, about 24 blocks off.
    let [.., (stopped, to)] = placed[..] else {
        panic!("{placed:?}")
    };
    let along = [speed * titan.yaw.sin(), 0.0, speed * titan.yaw.cos()];
    let on_way = |&(at, p): &(f32, [f32; 3])| {
        distance(p, std::array::from_fn(|k| from[k] + along[k] * at)) < 1e-3
    };
    assert!(
        moved.is_empty() && placed.len() >= 2,
        "{moved:?} {placed:?}"
    );
    assert!(
        late(stopped, 2.0) && placed.iter().all(on_way),
        "{placed:?}"
    );
    let rolled_off = distance(from, to);
    assert!((23.0..26.0).contains(&rolled_off), "{rolled_off}");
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
        let (cx, cz) = (from[0] + along[0] * at, from[2] + along[2] * at);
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
    // Walled: it stops where its box meets the wall's face, told there at its roll's end.
    let (titan, seen) = fight(&mut t, true);
    let (_, _, placed, moved) = course(&titan, &seen);
    let [.., (stopped, stood)] = placed[..] else {
        panic!("{placed:?}")
    };
    assert!(
        moved.is_empty() && late(stopped, 2.0),
        "{moved:?} {placed:?}"
    );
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
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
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
    (stats[PHYSICAL_DAMAGE], stats[OUTGOING_DAMAGE]) = (7.0, 1.0);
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

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans steps WP1 and B1): the Weeping
/// Prophet as `!titan 2 hard 35` bears it is a level-9 boss of shadow_tower.yaml's Hard numbers
/// that chases at MovementSpeed 68. Its eyes' stats effect (FACT: MaxHealth × 0.2, PhysicalDamage
/// × 0.5), put on it at its birth here, keeps its 35 % share of the new most, and its today's
/// moves' swing made a spell hit (made up) still deals its PhysicalDamage at birth, tuning.yaml's
/// 1 × it, times its stat 12.
#[test]
fn a_titans_spell_damage_is_its_physical_damage_at_birth_whatever_its_effects() {
    use std::sync::Arc;
    use trove_world::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    use trove_world::tower::TowerData;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    let (creature, effect) = (
        "npc/shadowtitan/prophet",
        "abilities/npc/shadowtitan/prophet_eyeshake_eye_spawn_stats",
    );
    let mut prophet = content.prefabs.get(creature).unwrap().clone();
    let own = prophet.at_spawn.get_or_insert_with(Default::default);
    own.effects.push(effect.to_owned());
    let prefabs = std::iter::once(prophet).chain(content.prefabs.iter().cloned());
    let prefabs = trove_content::tables::Prefabs::from_prefabs(prefabs);
    let content = Arc::new(content.with_prefabs(prefabs));
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t =
        crate::common::Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let still = Rotation::default();
    let at = Position::new(1.5, 32.0, -0.5);
    t.registry
        .move_player(SessionId(1), at, still, [0.0; 3])
        .unwrap();
    let (_, mut seed) = (content.titan_seed(2, trove_world::tower::Difficulty::Hard)).unwrap();
    seed.health = Some(seed.max_health * 0.35);
    (seed.swing.health_share, seed.swing.damage_type) = (0.0, 1);
    // Its left slap alone, as today's move (since step WP5 none of its moves is).
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 3);
        sequence.moves.iter_mut().for_each(|mv| mv.engine = false);
    }
    seed.plan = Some(Arc::new(plan));
    // No mob shot reads it before WP6b.
    assert_eq!(seed.stats.stat(27), 1.0);
    let mut now = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let titan = spawned.mobs[0].clone();
    let hard = TowerData::builtin().titan_stats.at(creature, 9).unwrap();
    assert_eq!(titan.max_health, hard.health);
    assert_eq!(titan.speed, 68.0);
    let health = (to(&spawned.events, 1).into_iter()).find_map(|event| match event {
        WorldEvent::MobHealth { mob, health } if mob == titan.entity => Some(health),
        _ => None,
    });
    let share = health.unwrap() / (hard.health * 0.2);
    assert!((share - 0.35).abs() < 1e-6, "{share}");
    let ([x, y, z], (sin, cos)) = (titan.position, titan.yaw.sin_cos());
    let before = Position::new(x + 2.0 * sin, y, z + 2.0 * cos);
    t.registry
        .move_player(SessionId(1), before, still, [0.0; 3])
        .unwrap();
    let until = now + Duration::from_secs(30);
    let amount = loop {
        assert!(now < until, "no hit");
        now += TICK;
        let hurt = (to(&t.registry.tick(now), 1).into_iter()).find_map(|event| match event {
            WorldEvent::PlayerHurt {
                attacker, amount, ..
            } if attacker == titan.entity => Some(amount),
            _ => None,
        });
        if let Some(amount) = hurt {
            break amount;
        }
    };
    let dealt = hard.stats[&PHYSICAL_DAMAGE] * hard.stats[&OUTGOING_DAMAGE];
    assert_eq!(amount, f64::from(dealt));
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step WP2a): an idle Weeping Prophet
/// is met by its 20 shapes where its idle loop holds them (step WP2b), not by a column at its feet
/// or its 5 × 2.5 × 5 box. Wherever the loop has them (FACT, the probe), a bullet a block over its
/// top, and one through its box clear of every shape, miss; one 5 up hits it, and so does one down
/// beside its left sleeve, which its rest pose leaves clear. A blast (made up) before its chest,
/// and a swing beside its left eye, hit it. Alice stays within its reach, so it holds.
#[test]
fn a_titans_compound_shapes_take_bullets_swings_and_blasts_where_its_box_would_not() {
    use std::{f32::consts::SQRT_2, sync::Arc};
    use trove_content::tables::*;
    use trove_world::{abilities::AbilityInput, ability_entities::ShotHit, combat::MeleeReach};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    // A straight bullet of 100, and one whose life's end spawns a ball of radius 1 of 100.
    let mut hit = Projectile::default().hit;
    (hit.hit.flat, hit.hit.damage_type) = (100, 0);
    let (bullet, ending, blast) = (
        "abilities/test/bullet",
        "abilities/test/end",
        "abilities/test/blast",
    );
    let prefab = |path: &str, components: Vec<u64>| Prefab {
        path: path.into(),
        components,
        gravity: Some(0.0),
        ..Default::default()
    };
    let mut shot = prefab(bullet, vec![0x2E, 0xAE]);
    shot.projectile = Some(Projectile::default());
    shot.projectile.as_mut().unwrap().hit = hit.clone();
    let mut ends = prefab(ending, vec![0x2E, 0xAE, 0x146]);
    ends.projectile = Some(Projectile::default());
    ends.projectile.as_mut().unwrap().impact_at_end = true;
    ends.spawner = Some(Spawner::default());
    ends.spawner.as_mut().unwrap().prefab = blast.into();
    let mut bursts = prefab(blast, vec![0x2E, 0xB2]);
    let shape = Some(MeleeShape::Sphere { radius: 1.0 });
    let (offset, max_targets) = ([0.0; 3], 100);
    bursts.explosion = Some(Explosion {
        hit,
        shape,
        offset,
        max_targets,
        removes: true,
    });
    // The second's life ends √2 blocks along its way.
    let shooter = |life: f32, bullet: &str| AbilityUse {
        path: format!("{bullet}_shooter"),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life,
            bullets: vec![bullet.into()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let uses = [shooter(1.0, bullet), shooter(SQRT_2 / 30.0, ending)];
    let prefabs =
        Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([shot, ends, bursts]));
    let uses = AbilityUses::from_uses(uses).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let mut alice = PlayerSeed::new(t.account("Alice"));
    alice.base_stats[27] = 1.0;
    t.registry
        .join_hub(&mut t.store, SessionId(1), alice)
        .unwrap();
    let stand = |t: &mut Harness, [x, y, z]: [f32; 3]| {
        let (at, still) = (Position::new(x, y, z), Rotation::default());
        t.registry
            .move_player(SessionId(1), at, still, [0.0; 3])
            .unwrap();
    };
    stand(&mut t, [1.5, 32.0, -0.5]);
    // It draws nothing and never turns.
    let (_, mut seed) = (content.titan_seed(2, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences
        .iter_mut()
        .for_each(|sequence| sequence.weight = 0);
    seed.plan = Some(Arc::new(plan));
    seed.tags.push("norotate".into());
    let mut now = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let prophet = spawned.mobs[0].clone();
    // Its frame: x to its left, y up, z ahead.
    let ([fx, fy, fz], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        [fx + x, fy + y, fz + z]
    };
    let hits = |told: &[WorldEvent]| {
        let on = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == prophet.entity);
        told.iter().filter(on).count()
    };
    // Each from Alice 2.5 above its feet: where from, which way, and its hits.
    let shots = [
        // 1.04 or more over every shape.
        (bullet, [1.0, 8.47, 0.0], [-1.0, 0.0, 0.0], 0),
        // Through its box, 0.43 or more from every shape.
        (bullet, [3.0, 0.2, 1.2], [-1.0, 0.0, 0.0], 0),
        // Through its head, 0.56 or more inside a shape.
        (bullet, [4.0, 5.0, 0.0], [-1.0, 0.0, 0.0], 1),
        // A blast 4.5 up and 1 before it, 0.17 to 0.22 from a shape, its way 0.17 clear of them.
        (ending, [0.0, 4.5, 1.0 + SQRT_2], [0.0, 0.0, -1.0], 1),
        // Down beside its left sleeve, 0.6 before it, which the loop fills, its sleeve or its eye
        // 0.28 or more inside; its rest pose leaves it 0.29 clear.
        (bullet, [1.8, 5.6, 0.6], [0.0, -1.0, 0.0], 1),
    ];
    for (counter, (bullet, from, along, wanted)) in (1i64..).zip(shots) {
        stand(&mut t, place([0.0, 2.5, 0.0]));
        let (path, item, hit) = (
            format!("{bullet}_shooter"),
            counter.unsigned_abs(),
            ShotHit::Full,
        );
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit,
        };
        let (origin, direction) = (place(from), way(along));
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, now), 1));
        for _ in 0..30 {
            now += TICK;
            told.extend(to(&t.registry.tick(now), 1));
        }
        let fired = told
            .iter()
            .any(|event| matches!(event, WorldEvent::BulletFired { .. }));
        assert!(fired && hits(&told) == wanted, "{from:?} {told:?}");
    }
    // A ball of 1.2 about Alice's feet beside its left eye, 6.2 up: 0.93 or less from a shape.
    stand(&mut t, place([3.3, 6.2, 0.6]));
    let shape = MeleeShape::Sphere { radius: 1.2 };
    let reach = MeleeReach {
        shape,
        on_bone: false,
        sweep: None,
    };
    let swing = Strike::Melee {
        yaw: Some(prophet.yaw),
        reach,
        ability: false,
    };
    let blow = DamageInfo {
        flat: 100,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let struck = t
        .registry
        .strike(SessionId(1), swing, Some(&blow), now, &|_| true);
    assert_eq!(hits(&to(&struck.unwrap().events, 1)), 1);
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step WP2b): a Titan's shapes
/// stand where what it plays holds them. A Weeping Prophet at 35 %, tagged `norotate`, its Laser
/// Barrage alone, Alice within its reach, so it holds. From 3 s into `disco` its left eye lies on
/// the floor, (2.47, 0.74, 4.28) blocks from its feet: a bullet from ahead through the eye's rest
/// place, (1.87, 6.62, 0.03), passes 1.09 or more from every shape and misses (at rest 0.83 inside
/// one), and one at the dropped eye hits it (at rest 2.11 clear) (FACT, the probe).
#[test]
fn a_titans_shapes_follow_what_it_plays_so_its_dropped_eye_takes_the_hit() {
    use std::sync::Arc;
    use trove_content::tables::*;
    use trove_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    // A straight bullet of 100 at 30 blocks a second.
    let (bullet, mut flies) = ("abilities/test/bullet", Projectile::default());
    (flies.hit.hit.flat, flies.hit.hit.damage_type) = (100, 0);
    let shot = Prefab {
        path: bullet.into(),
        components: vec![0x2E, 0xAE],
        gravity: Some(0.0),
        projectile: Some(flies),
        ..Default::default()
    };
    let shooter = AbilityUse {
        path: format!("{bullet}_shooter"),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![bullet.into()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([shot]));
    let uses = AbilityUses::from_uses([shooter]).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let mut alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    alice.base_stats[27] = 1.0;
    let joined = t.registry.join_hub(&mut t.store, SessionId(1), alice);
    joined.unwrap();
    let (_, mut seed) = (content.titan_seed(2, trove_world::tower::Difficulty::Normal)).unwrap();
    seed.health = Some(seed.max_health * 0.35);
    seed.tags.push("norotate".into());
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 2);
    }
    seed.plan = Some(Arc::new(plan));
    let (start, mut used) = (Instant::now(), None::<Instant>);
    let mut now = start;
    let prophet = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
    // Its frame: x to its left, y up, z ahead.
    let ([fx, fy, fz], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        [fx + x, fy + y, fz + z]
    };
    let [x, y, z] = place([0.0, 2.5, 0.0]);
    let (at, still) = (Position::new(x, y, z), Rotation::default());
    t.registry
        .move_player(SessionId(1), at, still, [0.0; 3])
        .unwrap();
    while used.is_none_or(|from| now - from < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(10), "no use");
        now += TICK;
        let told = to(&t.registry.tick(now), 1);
        let use_of = |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
        used = used.or(told.iter().any(use_of).then_some(now));
    }
    // Through the rest place, from 3.3 before it, then from 2 before it at the dropped eye.
    let shots = [([1.87, 6.62, 3.3], -1.0, 0), ([2.47, 0.74, 2.0], 1.0, 1)];
    for (counter, (from, along, wanted)) in (1i64..).zip(shots) {
        let (path, item, hit) = (
            format!("{bullet}_shooter"),
            counter.unsigned_abs(),
            ShotHit::Full,
        );
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit,
        };
        let (origin, direction) = (place(from), way([0.0, 0.0, along]));
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, now), 1));
        for _ in 0..15 {
            now += TICK;
            told.extend(to(&t.registry.tick(now), 1));
        }
        let on = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == prophet.entity);
        assert_eq!(told.iter().filter(on).count(), wanted, "{from:?}");
    }
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step WP2a, C14): an idle Shadow
/// Hydrakken's first `COL_torso` capsule, r 3 and 15 from end to end along its bone's z, which
/// points to its left, lies centred on the bone (FACT `FUN_1407f1e40`, `FUN_1408c7fb0`). Wherever
/// its idle loop has its shapes (FACT, the probe), a bullet from ahead across its right half, 4.5
/// to the right of the bone and 2.5 up, hits it, every other shape 0.99 or more off; one 12.5 to
/// its left and 1 up, which a capsule laid from the bone would take, passes 0.95 or more from
/// every shape and misses. Its ends lie inside its shoulders' balls, so no bullet tells where they
/// end. Its second, r 2.5 and 13 from end to end, stands at its offset (0, −1, −5) from the bone,
/// times its scale 2 (FACT `FUN_1408c7fb0`): a bullet from 8 up down through it hits it, 2.2 or
/// more inside it and 2.2 or more clear of where its offset unscaled or ignored would put it; one
/// 6.75 along it from its centre, 0.23 or more past its end, misses, which a capsule 13 between its
/// caps' centres would take (C20), and so would one given a mob capsule's entry rule, which a
/// compound's capsules do not take (FACT `FUN_14077c6a0`). Bob stands at its feet, so it holds.
#[test]
fn a_titans_torso_capsule_lies_centred_on_its_bone() {
    use std::sync::Arc;
    use trove_content::tables::*;
    use trove_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    // A straight bullet of 100 at 30 blocks a second, for 9 blocks.
    let (bullet, mut flies) = ("abilities/test/bullet", Projectile::default());
    (flies.hit.hit.flat, flies.hit.hit.damage_type) = (100, 0);
    let shot = Prefab {
        path: bullet.into(),
        components: vec![0x2E, 0xAE],
        gravity: Some(0.0),
        projectile: Some(flies),
        ..Default::default()
    };
    let shooter = AbilityUse {
        path: format!("{bullet}_shooter"),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed: 30.0,
            life: 0.3,
            bullets: vec![bullet.into()],
            ..Shooter::default()
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([shot]));
    let uses = AbilityUses::from_uses([shooter]).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let mut seed = PlayerSeed::new(t.account(name)).with_max_health(1e9);
        seed.base_stats[27] = 1.0;
        let joined = t.registry.join_hub(&mut t.store, SessionId(session), seed);
        joined.unwrap();
    }
    let (_, mut seed) = (content.titan_seed(4, trove_world::tower::Difficulty::Normal)).unwrap();
    seed.tags.push("norotate".into());
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences
        .iter_mut()
        .for_each(|sequence| sequence.weight = 0);
    seed.plan = Some(Arc::new(plan));
    let mut now = Instant::now();
    let hydra = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
    // Its frame: x to its left, y up, z ahead.
    let ([fx, fy, fz], (sin, cos)) = (hydra.position, hydra.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        [fx + x, fy + y, fz + z]
    };
    let stand = |t: &mut Harness, session, at| {
        let [x, y, z] = place(at);
        let (at, still) = (Position::new(x, y, z), Rotation::default());
        (t.registry
            .move_player(SessionId(session), at, still, [0.0; 3]))
        .unwrap();
    };
    stand(&mut t, 2, [0.0; 3]);
    for _ in 0..10 {
        now += TICK;
        t.registry.tick(now);
    }
    // From 3 before it, 9 blocks back, across its right half, then 12.5 to its left; from 8 up,
    // down through its second `COL_torso`, then past that one's left end.
    let (back, down) = ([0.0, 0.0, -1.0], [0.0, -1.0, 0.0]);
    let shots = [
        ([-4.48, 2.5, 3.0], back, 1),
        ([12.43, 1.0, 3.0], back, 0),
        ([0.0, 8.0, -12.25], down, 1),
        ([6.75, 8.0, -12.4], down, 0),
    ];
    for (counter, ([x, y, z], along, wanted)) in (1i64..).zip(shots) {
        stand(&mut t, 1, [x, y - 1.0, z]);
        let (path, item, hit) = (
            format!("{bullet}_shooter"),
            counter.unsigned_abs(),
            ShotHit::Full,
        );
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit,
        };
        let (origin, direction) = (place([x, y, z]), way(along));
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, now), 1));
        for _ in 0..15 {
            now += TICK;
            told.extend(to(&t.registry.tick(now), 1));
        }
        let fired = told
            .iter()
            .any(|event| matches!(event, WorldEvent::BulletFired { .. }));
        let on = |event: &&WorldEvent| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == hydra.entity);
        assert!(fired && told.iter().filter(on).count() == wanted, "{x} {z}");
    }
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step WP3): the Weeping Prophet's
/// slaps on the engine, the shape at each hit moment at the tentacle's tip and again at
/// `root_JNT`, its base, with one hit set. At 50 %, its combo alone (left, right, left), Alice 1.5
/// blocks before it, where only the base reaches her: its uses come 1.233 and 2.333 s apart, and
/// hit her 0.533 s into the first and last and 0.567 and 1.367 s into the right one, each for its
/// PhysicalDamage (made up). Tagged `norotate`, so it never sets off, Alice 4.75 before it, past
/// its base's reach: the left tip hits her 0.533 s in. Alice 20 before it, its right slap, its
/// gate opened (made up) so that it starts that far: it walks at half its speed from 0.367 to
/// 2.3 s, then at full speed, and keeps its yaw from 1.1 to 1.733 s, though she steps aside at
/// 1.2 s.
#[test]
fn a_titans_slaps_hit_at_their_tip_and_base_and_pace_by_their_keys() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    let joined = t.registry.join_hub(&mut t.store, SessionId(1), seed);
    let alice = crate::common::joined_entity(&joined.unwrap(), 1);
    let (tick, still, mut now) = (TICK.as_secs_f32(), Rotation::default(), Instant::now());
    let speed = tuning().ai.chase_speed();
    // One fight of `secs` from its first use: its sequence `drawn` alone, `gated` or not, turning
    // or not, Alice `ahead` of it and from 1.2 s `aside` too; the Prophet, and what Alice is told,
    // at seconds from its first use.
    let mut fight = |t: &mut Harness,
                     (drawn, gated): (usize, bool),
                     turns: bool,
                     ahead: f32,
                     aside: f32,
                     secs: f32| {
        let (_, mut seed) =
            (content.titan_seed(2, trove_world::tower::Difficulty::Normal)).unwrap();
        seed.health = Some(seed.max_health * 0.5);
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        (stats[PHYSICAL_DAMAGE], stats[OUTGOING_DAMAGE]) = (7.0, 1.0);
        seed.stats = CombatStats::from_values(stats);
        seed.tags.extend((!turns).then(|| "norotate".to_owned()));
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for (index, sequence) in plan.sequences.iter_mut().enumerate() {
            assert!(index < 3 || sequence.moves.iter().all(|mv| mv.engine));
            sequence.weight *= u32::from(index == drawn);
            if !gated {
                sequence.gate = None;
            }
        }
        seed.plan = Some(Arc::new(plan));
        let prophet = t
            .registry
            .spawn_mobs(SessionId(1), seed, 1, now)
            .unwrap()
            .mobs[0]
            .clone();
        let ([x, y, z], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
        let put = |t: &mut Harness, aside: f32| {
            let (px, pz) = (x + ahead * sin + aside * cos, z + ahead * cos - aside * sin);
            let moved =
                t.registry
                    .move_player(SessionId(1), Position::new(px, y, pz), still, [0.0; 3]);
            moved.unwrap();
        };
        put(t, 0.0);
        let (start, mut used, mut seen) = (now, None::<Instant>, Vec::new());
        while used.is_none_or(|from| (now - from).as_secs_f32() < secs) {
            assert!(now - start < Duration::from_secs(10), "no slap");
            now += TICK;
            let events = to(&t.registry.tick(now), 1);
            let uses = |event: &WorldEvent| matches!(event, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
            if used.is_none() && events.iter().any(uses) {
                used = Some(now);
            }
            let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
            if (1.2..1.2 + tick).contains(&at) {
                put(t, aside);
            }
            seen.extend(events.into_iter().map(|event| (at, event)));
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        (prophet.entity, seen)
    };
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    // Its uses and its hits on Alice: (seconds, slot or amount).
    let told = |prophet: EntityId, seen: &[(f32, WorldEvent)]| {
        let (mut uses, mut hits) = (Vec::new(), Vec::new());
        for (at, event) in seen {
            match *event {
                WorldEvent::MobAttack { mob, slot, .. } if mob == prophet => uses.push((*at, slot)),
                WorldEvent::PlayerHurt {
                    victim,
                    attacker,
                    amount,
                    ..
                } if attacker == prophet && victim == alice => hits.push((*at, amount)),
                _ => {}
            }
        }
        (uses, hits)
    };
    let (prophet, seen) = fight(&mut t, (5, true), true, 1.5, 0.0, 4.7);
    let (uses, hits) = told(prophet, &seen);
    let [(0.0, 3), (right, 4), (left, 3)] = uses[..] else {
        panic!("{uses:?}")
    };
    assert!(late(right, 1.233) && late(left - right, 2.333), "{uses:?}");
    let due = [0.533, right + 0.567, right + 1.367, left + 0.533];
    assert_eq!(hits.len(), due.len(), "{hits:?}");
    for ((at, amount), due) in hits.iter().zip(due) {
        assert!(late(*at, due) && *amount == 7.0, "{hits:?}");
    }
    let (prophet, seen) = fight(&mut t, (3, true), false, 4.75, 0.0, 4.7);
    let (_, hits) = told(prophet, &seen);
    assert!(
        matches!(hits[..], [(at, 7.0), ..] if late(at, 0.533)),
        "{hits:?}"
    );
    // Its course as told: (seconds, yaw, speed).
    let (prophet, seen) = fight(&mut t, (4, false), true, 20.0, 4.0, 4.7);
    let course: Vec<(f32, f32, f32)> = (seen.iter())
        .filter_map(|(at, event)| match *event {
            WorldEvent::MobMoved {
                mob, yaw, velocity, ..
            } if mob == prophet => Some((*at, yaw, velocity[0].hypot(velocity[2]))),
            WorldEvent::MobTurned { mob, yaw } if mob == prophet => Some((*at, yaw, f32::NAN)),
            _ => None,
        })
        .collect();
    let paced = |from: f32| {
        course
            .iter()
            .find(|(at, _, pace)| *at >= from && !pace.is_nan())
    };
    let early = |(at, _, pace): &&(f32, f32, f32)| *at < 0.367 && !pace.is_nan();
    let (_, _, before) = course.iter().rfind(early).unwrap();
    let (slowed, _, half) = paced(0.367).unwrap();
    let (sped, _, full) = paced(2.3).unwrap();
    assert!(
        (before - speed).abs() < 1e-3 && (half - speed / 2.0).abs() < 1e-3,
        "{course:?}"
    );
    assert!(
        late(*slowed, 0.367 + tick) && late(*sped, 2.3 + tick),
        "{course:?}"
    );
    assert!((full - speed).abs() < 1e-3, "{course:?}");
    let mut slow = (course.iter()).filter(|(at, ..)| (0.367 + 2.0 * tick..2.3).contains(at));
    assert!(slow.all(|(.., pace)| pace.is_nan() || (pace - half).abs() < 1e-3));
    let (_, held, _) = course.iter().rfind(|(at, ..)| *at < 1.1).unwrap();
    let turned = course.iter().find(|(at, yaw, _)| *at >= 1.1 && yaw != held);
    assert!(
        turned.is_some_and(|(at, ..)| (1.733..2.3).contains(at)),
        "{course:?}"
    );
}

/// Install-gated (`TROVE_INSTALL`), events only (the Shadow Titans review fix, C10 and C21, and
/// step T5): a Dreadnought that draws nothing, Alice standing 1.5 blocks before it, inside its
/// 0xDE f0 of 2, turns its back to her a tick before it edges away from her at its 0x56 f13 of
/// its chase speed, facing its way, and its stop turns it to her again. A Spike Walker tagged
/// `norotate`, Alice running round it 15 blocks out, curls and keeps its birth yaw for 10 s, past
/// its curl's chain.
#[test]
fn a_titan_backs_off_facing_its_way_and_one_of_norotate_never_turns() {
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
    // Its turns, and its moves with where they set off from, for 2 s.
    let mut course = Vec::new();
    while now - born < Duration::from_secs(2) {
        now += TICK;
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobTurned { mob, yaw } if mob == dreadnought.entity => {
                    course.push((now, yaw, None));
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    yaw,
                    velocity,
                    ..
                } if mob == dreadnought.entity => {
                    course.push((now, yaw, Some((position, velocity))))
                }
                _ => {}
            }
        }
    }
    let backs = course
        .iter()
        .position(|(_, _, moved)| moved.is_some_and(|(_, velocity)| velocity != [0.0; 3]));
    let backs = backs.expect("no back-off");
    assert!(backs > 0, "{course:?}");
    let ((set_off, yaw, moved), (turned, way, turn)) = (course[backs], course[backs - 1]);
    let (from, [vx, _, vz]) = moved.unwrap();
    let share = content.prefabs.get("npc/shadowtitan/dreadnought");
    let back = dreadnought.speed * 0.1 * share.and_then(|p| p.back_pace).unwrap();
    assert!((vx.hypot(vz) - back).abs() < 1e-3, "{vx} {vz} {back}");
    assert!(
        vx * (her[0] - from[0]) + vz * (her[2] - from[2]) < 0.0,
        "away from her"
    );
    // Its back to her a tick before it sets off, and to her again as it stops.
    let its_way = turn.is_none() && turned + TICK == set_off && yaw == way;
    assert!(
        its_way && angle_between(way, yaw_to(her, from)) < 1e-3,
        "{course:?}"
    );
    let stops = course[backs..]
        .iter()
        .find_map(|(_, yaw, moved)| match moved {
            Some((at, velocity)) if *velocity == [0.0; 3] => Some((*at, *yaw)),
            _ => None,
        });
    let (stood, faces) = stops.expect("no stop");
    assert!(
        angle_between(faces, yaw_to(stood, her)) < 1e-3,
        "{course:?}"
    );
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
/// Daughter's whole fight (step LU4), the Spike Walker's stomps and Spikebots, the Prophet's whole
/// fight (steps WP4 and WP5) and the Pinata God's (step PG1) are.
/// The eye shake's spawn is ready, and so is the eye's shot (step WP6b), and the dino tamer's
/// summon too since its step DT1, and the tombraiser's basic attack, a player's 0x184, is ready
/// (its step TR9).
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
    let (walker, prophet, pinata, luna) = (engine(1), engine(2), engine(3), engine(6));
    assert!(walker[1] && walker[2] && walker[5], "{walker:?}");
    assert!(prophet.iter().all(|on| *on), "{prophet:?}");
    assert!(pinata.iter().all(|on| *on), "{pinata:?}");
    assert!(luna.iter().all(|on| *on), "{luna:?}");
    let ready = |path: &str| {
        let path = format!("abilities/{path}");
        trove_content::tables::Readiness::of_chain(&path, &content.prefabs).chain_ready()
    };
    assert!(ready("npc/shadowtitan/prophet_eyeshake_eye_spawn"));
    let shot = "abilities/npc/shadowtitan/prophet_floateye_shoot";
    assert!(trove_content::tables::Readiness::of_brain_use(shot, &content.prefabs).chain_ready());
    assert!(ready("dinotamer/meat_summon_effect_spawnnpc_dps"));
    let tombraiser = (content.abilities).readiness("abilities/tombraiser/basic_attack_normal");
    assert!(tombraiser.is_some_and(trove_content::tables::Readiness::is_ready));
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step WP4): a Weeping Prophet at 90 %
/// in an adventure world, tagged `norotate`, drawing its Rain of Woe alone, a made-up
/// PhysicalDamage of 7. At its `woe`'s 7 small keys 2 tears each, and 6 at the large one, leave its
/// posed `VFX_head` in owner form at [1, 1, 1] in the head's posed frame times a factor in 1 to 10,
/// turned by a yaw within 90° (60° for the six), each drawn anew: at the keys (0.49, −0.55, 1.57)
/// and (0.87, 1.45, 0.38) in its frame (FACT, the probe). Tears and bursts name it as caster, of
/// team 2, and as what they came from (Shadow Titans step T2). Bob, put a block aside from where
/// the first lands, takes its burst's 15 + 3 × 7 in the mob's form, pushed from the burst, which
/// wears the ground under it (f31 10 less the falloff) and goes within 0.1 s. At 80 %, its Eye
/// Shake alone, its first eye is born at its posed `VFX_eye_R`, 5 to 6 up, and falls at 10 blocks a
/// second squared. Killed at its first tear's birth in a PvP world, the bursts of its tears that
/// land after its removal hurt and wear nothing.
#[test]
fn a_titans_tears_leave_its_head_at_their_launch_and_burst_where_they_land_and_its_eyes_fall() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, PHYSICAL_DAMAGE};
    use trove_world::{HitForm, HitKind};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name));
        let joined = (t.registry).join(&mut t.store, world, SessionId(session), seed);
        joined.unwrap();
    }
    let (still, tick) = (Rotation::default(), TICK.as_secs_f32());
    let put = |t: &mut Harness, session, [x, y, z]: [f32; 3]| {
        let moved =
            (t.registry).move_player(SessionId(session), Position::new(x, y, z), still, [0.0; 3]);
        moved.unwrap();
    };
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    let unturned = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let turn = |q, v| trove_content::granny::Matrix::compose([0.0; 3], q, unturned).apply(v);
    // The world's `p` in the frame of a mob at `feet` facing `yaw`.
    let framed = |p: [f32; 3], feet: [f32; 3], yaw: f32| {
        let ([x, y, z], (sin, cos)) = (std::array::from_fn(|k| p[k] - feet[k]), yaw.sin_cos());
        [x * cos - z * sin, y, x * sin + z * cos]
    };
    let creature = "npc/shadowtitan/prophet";
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    // A Prophet at `share` drawing `drawn` alone, Alice 6 blocks behind it and Bob 25.
    let titan = |t: &mut Harness, share: f64, drawn: usize, now: Instant| {
        let (_, mut seed) =
            (content.titan_seed(2, trove_world::tower::Difficulty::Normal)).unwrap();
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        (stats[PHYSICAL_DAMAGE], stats[OUTGOING_DAMAGE]) = (7.0, 1.0);
        seed.stats = CombatStats::from_values(stats);
        seed.health = Some(seed.max_health * share);
        seed.tags.push("norotate".to_owned());
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for (index, sequence) in plan.sequences.iter_mut().enumerate() {
            sequence.weight *= u32::from(index == drawn);
        }
        seed.plan = Some(Arc::new(plan));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        let ([x, y, z], (sin, cos)) = (spawned.mobs[0].position, spawned.mobs[0].yaw.sin_cos());
        for (session, behind) in [(1, 6.0), (2, 25.0)] {
            put(t, session, [x - behind * sin, y, z - behind * cos]);
        }
        spawned.mobs[0].clone()
    };
    // Every event of `secs` from its first use, at seconds from it, `step` after each tick.
    type Step<'a> = &'a mut dyn FnMut(&mut Harness, &[WorldEvent]);
    let fight = |t: &mut Harness, now: &mut Instant, prophet: &MobView, secs: f32, step: Step| {
        let (start, mut from, mut seen) = (*now, None::<Instant>, Vec::new());
        while from.is_none_or(|from| (*now - from).as_secs_f32() < secs) {
            assert!(*now - start < Duration::from_secs(10), "no use");
            *now += TICK;
            let events = to(&t.registry.tick(*now), 1);
            let used = |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
            from = from.or(events.iter().any(used).then_some(*now));
            step(t, &events);
            let at = from.map_or(-1.0, |from| (*now - from).as_secs_f32());
            seen.extend(events.into_iter().map(|event| (at, event)));
        }
        t.registry.despawn_mobs(SessionId(1), *now).unwrap();
        seen
    };
    let mut now = Instant::now();
    let prophet = titan(&mut t, 0.9, 1, now);
    let (feet, yaw, ground) = (prophet.position, prophet.yaw, prophet.position[1]);
    // At the first tear's birth Bob goes a block aside from where it lands.
    let mut first: Option<([f32; 3], [f32; 3])> = None;
    let seen = fight(&mut t, &mut now, &prophet, 5.4, &mut |t, events| {
        let tear = events.iter().find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((view.position, view.velocity?)),
            _ => None,
        });
        if let (None, Some(([px, py, pz], [vx, vy, vz]))) = (first, tear) {
            let fall = (vy + (vy * vy + 20.0 * (py - ground)).sqrt()) / 10.0;
            let (lx, lz, way) = (px + vx * fall, pz + vz * fall, vx.hypot(vz));
            first = Some(([lx, ground, lz], [lx - vz / way, ground, lz + vx / way]));
            put(t, 2, first.unwrap().1);
        }
    });
    let ((landing, bob), woe) = (first.unwrap(), content.keys.get(creature, "woe").unwrap());
    let born = |end: &str| -> Vec<(f32, &trove_world::ability_entities::AbilityEntityView)> {
        let born = seen.iter().filter_map(|(at, event)| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((*at, view)),
            _ => None,
        });
        born.filter(|(_, view)| view.prefab.ends_with(end))
            .collect()
    };
    let keys = (0..64).filter_map(|n| woe.nth(n));
    let keys =
        keys.filter_map(|(at, key)| (at < 5.4 && key.starts_with("VFX_cryTear")).then_some(at));
    let keys: Vec<f32> = keys.collect();
    let tears = born("crying_projectile");
    assert_eq!((keys.len(), tears.len()), (8, 20), "{keys:?}");
    let mut drawn = Vec::new();
    for (index, &(at, tear)) in tears.iter().enumerate() {
        let pose = woe.pose("VFX_head", at).unwrap();
        let head = pose.position.map(|axis| axis * scale);
        assert!(late(at, keys[(index / 2).min(7)]) && tear.caster == prophet.entity && tear.flies);
        assert!(
            tear.team == 2 && tear.parent == Some(prophet.entity),
            "{tear:?}"
        );
        assert!(gap(head, framed(tear.position, feet, yaw)) < 1e-3);
        // Its launch in the Prophet's frame against [1, 1, 1] in the head's: a factor and a yaw.
        let m = framed(tear.velocity.unwrap(), [0.0; 3], yaw);
        let u = turn(pose.orientation, [1.0; 3]);
        let factor = gap(m, [0.0; 3]) / 3.0f32.sqrt();
        let off =
            (m[1] - factor * u[1]).abs() + (m[0].hypot(m[2]) - factor * u[0].hypot(u[2])).abs();
        let yawed = (m[0].atan2(m[2]) - u[0].atan2(u[2])).to_degrees();
        let fan = [90.0, 60.0][usize::from(index >= 14)];
        assert!((1.0 - 1e-3..=10.0 + 1e-3).contains(&factor) && off < 1e-3);
        let yawed = (yawed + 540.0).rem_euclid(360.0) - 180.0;
        assert!(yawed.abs() <= fan + 0.01);
        drawn.push((factor, yawed));
    }
    // Each drawn anew: 20 draws spread over their ranges.
    let spread = |of: fn(&(f32, f32)) -> f32| {
        let all = drawn.iter().map(of);
        all.clone().fold(f32::MIN, f32::max) - all.fold(f32::MAX, f32::min)
    };
    assert!(spread(|d| d.0) > 2.0 && spread(|d| d.1) > 30.0, "{drawn:?}");
    let unit = |at: f32| turn(woe.pose("VFX_head", at).unwrap().orientation, [1.0; 3]);
    assert!(gap(unit(keys[0]), [0.49, -0.55, 1.57]) < 0.05);
    assert!(gap(unit(keys[7]), [0.87, 1.45, 0.38]) < 0.05);
    // The first tear's burst: its hit on Bob and its wear the next tick, then its removal.
    let blasts = born("crying_explosion");
    let near = blasts.iter().find(|(_, b)| gap(b.position, landing) < 0.5);
    let &(burst_at, burst) = near.unwrap();
    let next = |(at, _): &&(f32, WorldEvent)| (at - burst_at - tick).abs() < 1e-3;
    let next: Vec<&WorldEvent> = seen.iter().filter(next).map(|(_, e)| e).collect();
    let (dx, dz) = (bob[0] - burst.position[0], bob[2] - burst.position[2]);
    let pushed =
        |[px, _, pz]: [f32; 3]| (px * dx + pz * dz) / (px.hypot(pz) * dx.hypot(dz)) > 0.999;
    let hurt = |e: &&&WorldEvent| {
        matches!(e, WorldEvent::PlayerHurt { attacker, kind: HitKind::Mob, form: HitForm::Direct,
            amount, push: Some(push), .. }
            if *attacker == prophet.entity && *amount == 15.0 + 3.0 * 7.0 && pushed(*push))
    };
    assert!(burst.caster == prophet.entity && next.iter().any(|e| hurt(&e)));
    assert!(
        burst.team == 2 && burst.parent == Some(prophet.entity),
        "{burst:?}"
    );
    let worn = |e: &&&WorldEvent| matches!(e, WorldEvent::BlockDamaged { amount: 6..=10, power: 500, hitter, .. } if *hitter == prophet.entity);
    let gone = seen.iter().find(|(_, e)| matches!(e, WorldEvent::AbilityEntityGone { entity, .. } if *entity == burst.entity));
    assert!(next.iter().any(|e| worn(&e)));
    assert!(gone.is_some_and(|(at, _)| *at > burst_at + tick + 1e-3 && at - burst_at <= 0.1));
    // Eye Shake: its first eye, and the velocity told of it as it falls.
    let prophet = titan(&mut t, 0.8, 0, now);
    let (feet, yaw) = (prophet.position, prophet.yaw);
    let seen = fight(&mut t, &mut now, &prophet, 3.0, &mut |_, _| {});
    let shake = content.keys.get(creature, "shake").unwrap();
    let key = (0..64)
        .filter_map(|n| shake.nth(n))
        .find(|(_, key)| *key == "VFX_eyeShakeSpawn");
    let born = seen.iter().find_map(|(at, event)| match event {
        WorldEvent::MobSpawned(view) if view.owner == Some(prophet.entity) => Some((*at, view)),
        _ => None,
    });
    let (eye_at, eye) = born.unwrap();
    let posed = shake.pose("VFX_eye_R", eye_at).unwrap();
    let posed = posed.position.map(|axis| axis * scale);
    assert!(late(eye_at, key.unwrap().0) && gap(posed, framed(eye.position, feet, yaw)) < 1e-3);
    assert!(eye.kind == "prophet_eye" && (5.0..6.0).contains(&(eye.position[1] - ground)));
    let falls = seen.iter().filter_map(|(at, event)| match *event {
        WorldEvent::MobVelocity { mob, velocity } if mob == eye.entity && velocity[1] < 0.0 => {
            Some((at - eye_at, velocity[1]))
        }
        _ => None,
    });
    let falls: Vec<(f32, f32)> = falls.collect();
    let at_10 = |(after, vy): &(f32, f32)| (vy + 10.0 * after).abs() < 1e-3;
    assert!(falls.len() > 20 && falls.iter().all(at_10), "{falls:?}");
    // Killed at its first tear's birth, in a PvP world: the tears that land once it is gone burst,
    // and their bursts hurt and wear nothing, though Bob stands a block from where the first lands.
    let admin = trove_store::Actor::Admin { uid: 1000, pid: 1 };
    (t.registry.set_pvp(&mut t.store, admin, world, true, None)).unwrap();
    let prophet = titan(&mut t, 0.9, 1, now);
    let lethal = trove_content::tables::DamageInfo {
        flat: 1_000_000_000,
        ..trove_content::tables::DamageInfo::DEFAULT
    };
    let (start, mut killed, mut gone, mut seen) = (now, false, None::<Instant>, Vec::new());
    while gone.is_none_or(|at| now - at < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(10), "no tear");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let tear = events.iter().find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some((view.position, view.velocity?)),
            _ => None,
        });
        if let (false, Some(([px, py, pz], [vx, vy, vz]))) = (killed, tear) {
            let [x, y, z] = prophet.position;
            put(&mut t, 1, [x + 1.0, y, z]);
            let struck =
                t.registry
                    .strike(SessionId(1), Strike::Ability, Some(&lethal), now, &|_| true);
            assert_eq!(struck.unwrap().hits, 1);
            let fall = (vy + (vy * vy + 20.0 * (py - ground)).sqrt()) / 10.0;
            let (lx, lz, way) = (px + vx * fall, pz + vz * fall, vx.hypot(vz));
            put(&mut t, 2, [lx - vz / way, ground, lz + vx / way]);
            killed = true;
        }
        let removed = |e: &WorldEvent| matches!(e, WorldEvent::MobRemoved { mob, .. } if *mob == prophet.entity);
        gone = gone.or(events.iter().any(removed).then_some(now));
        seen.extend(events.into_iter().filter(|_| gone.is_some()));
    }
    let burst = |e: &WorldEvent| matches!(e, WorldEvent::AbilityEntitySpawned(view) if view.prefab.ends_with("crying_explosion"));
    let dealt = |e: &WorldEvent| {
        matches!(
            e,
            WorldEvent::PlayerHurt { .. } | WorldEvent::BlockDamaged { .. }
        )
    };
    assert!(
        seen.iter().any(burst) && !seen.iter().any(dealt),
        "{seen:?}"
    );
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step T2): a Weeping Prophet at
/// 80 % chasing Alice, kept 9 blocks ahead of it, draws its Eye Shake alone, then its Rain of Woe
/// alone. Through Eye Shake it chases on at 6.8 blocks a second, until its leash 30 blocks from
/// where it took her, and its turn word is not told, as shadow_tower.yaml's `ability_keys` has it;
/// through Rain of Woe it stands from its `movespeed_0` at 0.033 s to its `movespeed_100` at
/// 5.333 s, and chases again after.
#[test]
fn a_prophet_chases_through_its_eye_shake_and_stands_through_its_rain_of_woe() {
    use std::sync::Arc;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let (still, tick, mut now) = (Rotation::default(), TICK.as_secs_f32(), Instant::now());
    // A Prophet drawing `drawn` alone, Alice 9 ahead of it going along its velocity as told: its
    // ground speed at each tick at seconds from its use, and when its turn word was told.
    let mut run = |t: &mut Harness, drawn: usize| {
        let difficulty = trove_world::tower::Difficulty::Normal;
        let (_, mut seed) = content.titan_seed(2, difficulty).unwrap();
        seed.health = Some(seed.max_health * 0.8);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for (index, sequence) in plan.sequences.iter_mut().enumerate() {
            sequence.weight *= u32::from(index == drawn);
        }
        seed.plan = Some(Arc::new(plan));
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
        let prophet = spawned.mobs[0].clone();
        let ([x, y, z], (sin, cos)) = (prophet.position, prophet.yaw.sin_cos());
        let mut her = Position::new(x + 9.0 * sin, y, z + 9.0 * cos);
        (t.registry.move_player(SessionId(1), her, still, [0.0; 3])).unwrap();
        let (mut way, mut used) = ([0.0f32; 3], None::<Instant>);
        let (mut paces, mut flags) = (Vec::new(), Vec::new());
        while used.is_none_or(|from| now - from < Duration::from_millis(5_600)) {
            assert!(paces.len() < 500, "no use");
            now += TICK;
            for event in to(&t.registry.tick(now), 1) {
                match event {
                    WorldEvent::MobMoved { mob, velocity, .. } if mob == prophet.entity => {
                        way = velocity;
                    }
                    WorldEvent::MobAttack { mob, .. } if mob == prophet.entity => {
                        used = used.or(Some(now));
                    }
                    WorldEvent::MobAiFlags { mob, .. } if mob == prophet.entity => flags.push(now),
                    _ => {}
                }
            }
            paces.push((
                used.map(|from| (now - from).as_secs_f32()),
                way[0].hypot(way[2]),
            ));
            her = Position::new(her.x + way[0] * tick, her.y, her.z + way[2] * tick);
            (t.registry.move_player(SessionId(1), her, still, way)).unwrap();
        }
        t.registry.despawn_mobs(SessionId(1), now).unwrap();
        let flags = flags.iter().map(|at| (*at - used.unwrap()).as_secs_f32());
        (paces, flags.collect::<Vec<f32>>())
    };
    let within = |paces: &[(Option<f32>, f32)], from: f32, to: f32| -> Vec<f32> {
        let paces = paces
            .iter()
            .filter(|(at, _)| at.is_some_and(|at| (from..to).contains(&at)));
        paces.map(|(_, pace)| *pace).collect()
    };
    let chases = |pace: &f32| (pace - 6.8).abs() < 1e-3;
    let (shaking, flags) = run(&mut t, 0);
    assert!(within(&shaking, 0.0, 4.0).iter().all(chases), "{shaking:?}");
    assert!(!flags.iter().any(|at| (0.0..5.4).contains(at)), "{flags:?}");
    let (weeping, _) = run(&mut t, 1);
    let stands = within(&weeping, 0.033 + 2.0 * tick, 5.333);
    assert!(
        within(&weeping, 0.0, 0.033).iter().all(chases),
        "{weeping:?}"
    );
    assert!(stands.iter().all(|pace| *pace == 0.0), "{weeping:?}");
    assert!(within(&weeping, 5.333 + 2.0 * tick, 5.6).iter().any(chases));
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans steps WP6a, WP6b and B1): a Hard
/// Weeping Prophet at 80 % tagged `norotate`, its Eye Shake alone, its eyes' chance to back off
/// made 1 and the Titans' summons a made-up 1, so that no other eye stands in its first eye's
/// lines. Its first eye takes Alice, 15 off, walking aside at 1 (the server keeps her place): it
/// stands and uses slot 0 every 2 s, MovementSpeed × 0.6 on its sheet until 0.867 s in; 0.167 s in
/// a bolt leaves its origin at 45 for her box centre led by her velocity, and hits her naming the
/// eye for 2 × its owner's SpellDamage (FACT `FUN_140765e60`) × the eye's own stat 12, 2 × 12 × 600
/// (OBSERVED 103-463 capture 2026-11-14: 8 of 8 bolts while the Prophet lived). With her 25 off it
/// chases at its speed × 1.5 (FACT, its stats effect); 10 s after its aggro it takes Bob, 8 off,
/// and backs off at 0.4 of that, its back to him (INFERRED from the Dreadnought's, step T5),
/// using nothing meanwhile. Bob 15 off at 16 s, it stands
/// and uses slot 0 again, and it uses nothing with a wall between them from 19 s, with Alice
/// halfway between them from 24 s, and with Bob 48 off from 30 s (its `Shoot` gate, FACT
/// `FUN_140700920`); between, with Alice gone from its line at 27 s, it uses slot 0.
#[test]
fn a_titans_eyes_stand_off_chase_back_off_retarget_and_shoot_led_bolts_of_its_spell_damage() {
    use std::{f32::consts::FRAC_PI_2, sync::Arc};
    use trove_world::BlockPos;
    use trove_world::mobs::{angle_between, yaw_to};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let mut content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    let tuning = include_str!("../../../../data/tuning.yaml");
    let one = tuning.replace("titan_summons: 100", "titan_summons: 1");
    assert_ne!(one, tuning);
    let data = trove_world::data::Data::parse(
        include_str!("../../../../data/mobs.yaml"),
        include_str!("../../../../data/biomes.yaml"),
        &one,
        include_str!("../../../../data/traps.yaml"),
    );
    content.data = Arc::new(data.unwrap());
    let kind = content.data.by_prefab("npc/shadowtitan/prophet_minion_eye");
    let kind = content.mob_kinds.get_mut(&kind.unwrap()).unwrap();
    let mut plan = (**kind.zone_plan.as_ref().unwrap()).clone();
    plan.throws = Some(1.0);
    kind.zone_plan = Some(Arc::new(plan));
    let content = Arc::new(content);
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name)).with_max_health(1e9);
        let joined = (t.registry).join(&mut t.store, world, SessionId(session), seed);
        joined.unwrap();
    }
    let instance = t.registry.instance(world).unwrap();
    let [alice, bob] = [1, 2].map(|n| instance.player(SessionId(n)).unwrap().entity);
    let put = |t: &mut Harness, session, [x, y, z]: [f32; 3], way| {
        let at = Position::new(x, y, z);
        (t.registry)
            .move_player(SessionId(session), at, Rotation::default(), way)
            .unwrap();
    };
    let (_, mut seed) = (content.titan_seed(2, trove_world::tower::Difficulty::Hard)).unwrap();
    seed.health = Some(seed.max_health * 0.8);
    seed.tags.push("norotate".to_owned());
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 0);
    }
    seed.plan = Some(Arc::new(plan));
    let (start, tick) = (Instant::now(), TICK.as_secs_f32());
    let mut now = start;
    let prophet = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
    let ([x, ground, z], ahead) = (prophet.position, prophet.yaw);
    // `n` blocks from `at` along the bearing `yaw`, on the ground.
    let off =
        |at: [f32; 3], yaw: f32, n: f32| [at[0] + n * yaw.sin(), ground, at[2] + n * yaw.cos()];
    put(&mut t, 1, off([x, ground, z], ahead, -6.0), [0.0; 3]);
    // Each tick from the first eye's aggro: the seconds since, Alice, Bob and Alice's velocity,
    // and its events; the eye stands where its last bolt left, and is where it was told last.
    let (mut seen, mut eye, mut aggro, mut speed) = (Vec::new(), None, None::<Instant>, 0.0);
    let (mut placed, mut placing, mut last, mut went) = ([[0.0; 3]; 3], 0, [0.0; 3], [0.0; 3]);
    let (mut moved, mut bearing) = (([0.0; 3], [0.0; 3], start), 0.0);
    let reckon = |(at, velocity, from): ([f32; 3], [f32; 3], Instant), now: Instant| {
        let secs = (now - from).as_secs_f32();
        std::array::from_fn(|k| at[k] + velocity[k] * secs)
    };
    while aggro.is_none_or(|from| now - from < Duration::from_secs(33)) {
        assert!(now - start < Duration::from_secs(50), "no eye");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        for event in &events {
            match *event {
                WorldEvent::MobSpawned(ref view)
                    if view.owner == Some(prophet.entity) && eye.is_none() =>
                {
                    (eye, speed, placing) = (Some(view.entity), view.speed * 0.15, 1);
                    let ([her, him], aside) = ([15.0, 40.0], [ahead.cos(), 0.0, -ahead.sin()]);
                    placed = [
                        off(view.position, ahead, her),
                        off(view.position, ahead, him),
                        aside,
                    ];
                }
                WorldEvent::BulletFired { owner, origin, .. } if Some(owner) == eye => {
                    last = origin
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if Some(mob) == eye => (went, moved) = (velocity, (position, velocity, now)),
                WorldEvent::MobPosition {
                    mob,
                    position,
                    velocity,
                    ..
                } if Some(mob) == eye => moved = (position, velocity, now),
                WorldEvent::MobState { mob, .. } if Some(mob) == eye => aggro = aggro.or(Some(now)),
                _ => {}
            }
        }
        let s = aggro.map_or(-1.0, |from| (now - from).as_secs_f32());
        // Alice 25 off at 4.5 s; Bob 8 aside at 7 s.
        if placing == 2 && s >= 4.5 {
            (placed[0], placed[2]) = (off(last, ahead, 25.0), [0.0; 3]);
        } else if placing == 3 && s >= 7.0 {
            placed[1] = off(last, ahead + FRAC_PI_2, 8.0);
        }
        if [(1, true), (2, s >= 4.5), (3, s >= 7.0)].contains(&(placing, true)) {
            placing += 1;
            put(&mut t, 1, placed[0], placed[2]);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 4 && s >= 16.0 {
            // Bob 15 off it at 16 s, so that it stands, and Alice past its search.
            placing += 1;
            let at = reckon(moved, now);
            let yaw = yaw_to(at, placed[1]);
            (placed[0], placed[1]) = (off(at, yaw, -60.0), off(at, yaw, 15.0));
            put(&mut t, 1, placed[0], [0.0; 3]);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 4 && s >= 10.0 && went != [0.0; 3] {
            // Bob keeps as far from it as it moves, so that it backs off to 16 s.
            placed[1] = std::array::from_fn(|k| placed[1][k] + went[k] * tick);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 5 && s >= 19.0 {
            // At 19 s a wall halfway between them, 3 high and 5 wide.
            placing += 1;
            let at = reckon(moved, now);
            let (yaw, feet) = (yaw_to(at, placed[1]), ground.floor() as i32);
            let half = (at[0] - placed[1][0]).hypot(at[2] - placed[1][2]) / 2.0;
            for aside in -2..=2 {
                let [x, _, z] = off(off(at, yaw, half), yaw + FRAC_PI_2, aside as f32);
                let [x, z] = [x, z].map(|axis| axis.floor() as i32);
                let rock = t.instance(world).block_at(BlockPos::new(x, feet - 1, z));
                for up in 0..3 {
                    t.edit(2, BlockPos::new(x, feet + up, z), rock).unwrap();
                }
            }
        } else if placing == 6 && s >= 24.0 {
            // At 24 s Bob 15 off it clear of the wall, Alice halfway between them.
            placing += 1;
            let at = reckon(moved, now);
            bearing = yaw_to(at, placed[1]) + FRAC_PI_2;
            (placed[0], placed[1]) = (off(at, bearing, 7.5), off(at, bearing, 15.0));
            put(&mut t, 1, placed[0], [0.0; 3]);
            put(&mut t, 2, placed[1], [0.0; 3]);
        } else if placing == 7 && s >= 27.0 {
            // At 27 s Alice past its search again.
            placing += 1;
            placed[0] = off(reckon(moved, now), bearing, -60.0);
            put(&mut t, 1, placed[0], [0.0; 3]);
        } else if placing >= 8 && s >= 30.0 {
            // From 30 s Bob 48 off it, however it chases him.
            placing = 9;
            placed[1] = off(reckon(moved, now), bearing, 48.0);
            put(&mut t, 2, placed[1], [0.0; 3]);
        }
        seen.extend((s >= 0.0).then_some((s, placed, events)));
    }
    let eye = eye.unwrap();
    let all = || (seen.iter()).flat_map(|(s, p, events)| events.iter().map(move |e| (*s, *p, e)));
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let unit = |v: [f32; 3]| v.map(|k| k / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt());
    let used =
        |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == eye);
    let uses = all().filter_map(|(s, _, e)| (s < 9.0 && used(e)).then_some(s));
    let uses: Vec<f32> = uses.collect();
    let apart = |two: &[f32]| (two[1] - two[0] - 2.0).abs() < 1e-3;
    assert!(uses.len() >= 4 && uses.windows(2).all(apart), "{uses:?}");
    for &used in &uses {
        // Its bolt at 45 a second from its feet once landed, along her lead at her middle.
        let bolt = all().find_map(|(s, p, e)| match *e {
            WorldEvent::BulletFired {
                owner,
                origin,
                velocity,
                ..
            } if owner == eye && s >= used => Some((s, p, origin, velocity)),
            _ => None,
        });
        let (s, [her, _, way], origin, velocity) = bolt.unwrap();
        let rise = trove_world::motion::PLAYER_BOUNDS[1] / 2.0;
        let to_her = unit(std::array::from_fn(|k| {
            her[k] + rise * f32::from(k == 1) - origin[k]
        }));
        let led = unit(std::array::from_fn(|k| velocity[k] - way[k]));
        let fast = (velocity.iter().map(|k| k * k).sum::<f32>().sqrt() - 45.0).abs() < 1e-2;
        let (aimed, footed) = (
            (0..3).all(|k| (led[k] - to_her[k]).abs() < 1e-3),
            origin[1] == ground,
        );
        assert!(
            late(s, used + 0.167) && fast && aimed && (used < 1.5 || footed),
            "{used}"
        );
        let sheet = |due: f32, on: bool| {
            all().any(|(s, _, e)| matches!(e, WorldEvent::MobSheetChanged { mob, change }
            if *mob == eye && late(s, due) && change.added.iter().any(|(_, m)| m.modifier.stat == 8 && m.modifier.amount == 0.6) == on && (on || !change.removed.is_empty())))
        };
        assert!(sheet(used, true) && sheet(used + 0.867, false), "{used}");
    }
    assert!(all().any(|(.., e)| matches!(e, WorldEvent::PlayerHurt { victim, attacker, kind: trove_world::HitKind::Mob, amount, .. }
        if *victim == alice && *attacker == eye && *amount == 2.0 * 12.0 * 600.0)));
    // Standing until she goes 25 off, it chases her at its speed × 1.5; it takes Bob 10 s after
    // its aggro and backs off from him, its back to him, at 0.4 of that.
    let moves = |from: f32, to: f32| {
        all().filter_map(move |(s, p, e)| match *e {
            WorldEvent::MobMoved {
                mob,
                position,
                yaw,
                velocity,
                ..
            } if mob == eye && (from..to).contains(&s) => Some((position, p, yaw, velocity)),
            _ => None,
        })
    };
    let paced = |v: [f32; 3], pace: f32| {
        [pace, 0.6 * pace]
            .map(|pace| (v[0].hypot(v[2]) - pace).abs() < 1e-2)
            .contains(&true)
    };
    assert!(moves(1.5, 4.5).all(|(.., v)| v[0] == 0.0 && v[2] == 0.0));
    let chases = |(at, [her, ..], _, v): ([f32; 3], [[f32; 3]; 3], f32, [f32; 3])| {
        paced(v, speed) && angle_between(v[0].atan2(v[2]), yaw_to(at, her)) < 1e-2
    };
    assert!(moves(4.5, 7.0).any(chases));
    let taken = all().find(|(.., e)| matches!(e, WorldEvent::MobState { mob, state: MobState::Chase { target } } if *mob == eye && *target == bob));
    assert!(taken.is_some_and(|(s, ..)| (10.0..10.9).contains(&s)));
    let (at, [_, him, _], yaw, v) = moves(10.0, 16.0).find(|(.., v)| *v != [0.0; 3]).unwrap();
    let away = v[0] * (him[0] - at[0]) + v[2] * (him[2] - at[2]) < 0.0;
    assert!(paced(v, 0.4 * speed) && angle_between(yaw, yaw_to(him, at)) < 1e-3 && away);
    // It uses nothing while it backs off (FACT `FUN_14061afc0`): from its first move away from him
    // to its next move of another kind, more than one use's 2 s.
    let backs = |(at, [_, him, _], _, v): &([f32; 3], [[f32; 3]; 3], f32, [f32; 3])| {
        *v != [0.0; 3] && v[0] * (him[0] - at[0]) + v[2] * (him[2] - at[2]) < 0.0
    };
    let told = all().filter_map(|(s, p, e)| match *e {
        WorldEvent::MobMoved {
            mob,
            position,
            yaw,
            velocity,
            ..
        } if mob == eye && s >= 10.0 => Some((s, (position, p, yaw, velocity))),
        _ => None,
    });
    let told: Vec<_> = told.collect();
    let from = told.iter().position(|(_, m)| backs(m)).unwrap();
    let to = (told[from..].iter())
        .find(|(_, m)| !backs(m))
        .map_or(16.0, |(s, _)| *s);
    let backing = all().filter(|(s, ..)| (told[from].0..to).contains(s));
    assert!(
        to - told[from].0 > 2.0 && !backing.into_iter().any(|(.., e)| used(e)),
        "{to}"
    );
    // Bob 15 off from 16 s, it stands and uses slot 0 again; with the wall between them from 19 s
    // its `Shoot` gate finds no clear line, and it uses nothing.
    let uses = |from: f32, to: f32| {
        let within = |&(s, _, e): &(f32, _, &WorldEvent)| (from..to).contains(&s) && used(e);
        all().filter(within).count()
    };
    assert!(uses(16.0, 19.0) > 0 && uses(19.0 + 2.0 * tick, 24.0) == 0);
    // From 24 s Alice's body on its line, then from 30 s Bob past its 45, it uses nothing; between,
    // with the line clear, it uses slot 0.
    assert!(uses(24.0 + 2.0 * tick, 27.0) == 0 && uses(27.0, 30.0) > 0);
    assert_eq!(uses(30.0 + 2.0 * tick, 33.0), 0);
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step WP5): a Weeping Prophet at
/// 35 % in an adventure world, tagged `norotate`, its Laser Barrage alone, a made-up SpellDamage
/// of 5. At each of `disco`'s 21 beam keys a beam is born in owner form at its posed `eye_L_JNT`
/// (11) or `eye_R_JNT` (10), facing the bone's heading (C24), and goes 0.25 s later. Bob, 5 blocks
/// along the first, takes 10 + 4 × 5 at its first tick in the mob's form naming the Prophet,
/// pushed along it, its pulse 0.2 s later coming in his hit window (step B4); Alice, 14 along it,
/// takes nothing of it; a block 3 along it takes 1 wear a pulse.
#[test]
fn a_titans_lasers_leave_its_eyes_along_their_heading_and_hit_twice_as_far_as_they_reach() {
    use std::sync::Arc;
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, SPELL_DAMAGE};
    use trove_world::mobs::angle_between;
    use trove_world::{BlockPos, HitForm, HitKind};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name)).with_max_health(1e9);
        let joined = (t.registry).join(&mut t.store, world, SessionId(session), seed);
        joined.unwrap();
    }
    let instance = t.registry.instance(world).unwrap();
    let [alice, bob] = [1, 2].map(|n| instance.player(SessionId(n)).unwrap().entity);
    let put = |t: &mut Harness, session, [x, y, z]: [f32; 3]| {
        let at = Position::new(x, y, z);
        (t.registry)
            .move_player(SessionId(session), at, Rotation::default(), [0.0; 3])
            .unwrap();
    };
    let creature = "npc/shadowtitan/prophet";
    let (_, mut seed) = (content.titan_seed(2, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut stats: [f32; trove_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    (stats[SPELL_DAMAGE], stats[OUTGOING_DAMAGE]) = (5.0, 1.0);
    seed.stats = CombatStats::from_values(stats);
    seed.health = Some(seed.max_health * 0.35);
    seed.tags.push("norotate".to_owned());
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(index == 2);
    }
    seed.plan = Some(Arc::new(plan));
    let (start, tick) = (Instant::now(), TICK.as_secs_f32());
    let mut now = start;
    let prophet = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
    let (feet, yaw) = (prophet.position, prophet.yaw);
    // `n` blocks from `at` along the bearing `way`, on the ground.
    let off =
        |at: [f32; 3], way: f32, n: f32| [at[0] + n * way.sin(), feet[1], at[2] + n * way.cos()];
    put(&mut t, 1, off(feet, yaw, -6.0));
    // Each event of 8 s from its use, at seconds from it; at the first beam's birth Bob goes 5
    // along it, Alice 14, and a block 3 along it.
    let (mut seen, mut used, mut first) = (Vec::new(), None::<Instant>, None);
    while used.is_none_or(|from| now - from < Duration::from_secs(8)) {
        assert!(now - start < Duration::from_secs(10), "no use");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let use_of = |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == prophet.entity);
        used = used.or(events.iter().any(use_of).then_some(now));
        let beam = events.iter().find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view.clone()),
            _ => None,
        });
        if let (None, Some(beam)) = (&first, beam) {
            let way = beam.yaw.unwrap();
            put(&mut t, 2, off(beam.position, way, 5.0));
            put(&mut t, 1, off(beam.position, way, 14.0));
            let [x, _, z] = off(beam.position, way, 3.0).map(|k| k.floor() as i32);
            let block = BlockPos::new(x, beam.position[1].floor() as i32, z);
            t.edit(1, block, crate::common::RED).unwrap();
            first = Some((way, block));
        }
        let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
    }
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    let unturned = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let turn = |q, v| trove_content::granny::Matrix::compose([0.0; 3], q, unturned).apply(v);
    // The world's `p` in the Prophet's frame.
    let framed = |p: [f32; 3]| {
        let ([x, y, z], (sin, cos)) = (std::array::from_fn(|k| p[k] - feet[k]), yaw.sin_cos());
        [x * cos - z * sin, y, x * sin + z * cos]
    };
    let disco = content.keys.get(creature, "disco").unwrap();
    let keys = (0..64)
        .filter_map(|n| disco.nth(n))
        .filter_map(|(at, key)| match key {
            "VFX_eyeBeamLeft" => Some((at, "eye_L_JNT")),
            "VFX_eyeBeamRight" => Some((at, "eye_R_JNT")),
            _ => None,
        });
    let keys: Vec<(f32, &str)> = keys.collect();
    let beams = seen.iter().filter_map(|(at, event)| match event {
        WorldEvent::AbilityEntitySpawned(view) => Some((*at, view)),
        _ => None,
    });
    let beams: Vec<_> = beams.collect();
    let lefts = keys.iter().filter(|(_, bone)| *bone == "eye_L_JNT").count();
    assert_eq!((keys.len(), lefts, beams.len()), (21, 11, 21));
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    for (&(key, bone), &(at, beam)) in keys.iter().zip(&beams) {
        let pose = disco.pose(bone, at).unwrap();
        // C24: the yaw of its +x on the ground less a quarter turn (FACT `FUN_1409068f0`).
        let side = turn(pose.orientation, [1.0, 0.0, 0.0]);
        let heading = yaw + side[0].atan2(side[2]) - std::f32::consts::FRAC_PI_2;
        let placed = gap(pose.position.map(|k| k * scale), framed(beam.position)) < 1e-3;
        let faces = angle_between(beam.yaw.unwrap(), heading) < 1e-3;
        let owned = beam.caster == prophet.entity && !beam.flies && beam.velocity.is_none();
        assert!(late(at, key) && placed && faces && owned, "{key} {bone}");
        let gone = seen.iter().find(|(_, e)| matches!(e, WorldEvent::AbilityEntityGone { entity, .. } if *entity == beam.entity));
        assert!(gone.is_some_and(|(s, _)| s - at > 0.25 && s - at <= 0.25 + tick + 1e-3));
    }
    // The first beam's two pulses, a tick after its birth and 0.2 s later: the second wears the
    // block but comes in Bob's hit window.
    let ((way, block), born) = (first.unwrap(), beams[0].0);
    let pulses = |at: &[f32]| at.len() == 2 && late(at[0], tick) && late(at[1], tick + 0.2);
    let of_first = |s: f32| (born..born + 0.25 + tick).contains(&s);
    let along = |[x, _, z]: [f32; 3]| x * way.sin() + z * way.cos() > 0.999 * x.hypot(z);
    // Each hit on `who` while the first beam lives: when, and whether in its form and amount.
    let hurt = |who| -> Vec<(f32, bool)> {
        let hits = seen.iter().filter_map(|(s, e)| match e {
            WorldEvent::PlayerHurt { victim, .. } if *victim == who && of_first(*s) => Some((
                s - born,
                matches!(e, WorldEvent::PlayerHurt { attacker, kind: HitKind::Mob, form: HitForm::Direct, amount, push: Some(push), .. }
                    if *attacker == prophet.entity && *amount == 10.0 + 4.0 * 5.0 && along(*push)),
            )),
            _ => None,
        });
        hits.collect()
    };
    let on_bob = hurt(bob);
    let at: Vec<f32> = on_bob.iter().map(|hit| hit.0).collect();
    let first_pulse = at.len() == 1 && late(at[0], tick);
    assert!(first_pulse && on_bob.iter().all(|hit| hit.1), "{on_bob:?}");
    assert!(hurt(alice).is_empty(), "{:?}", hurt(alice));
    let worn = seen.iter().filter(|(s, e)| of_first(*s) && matches!(e, WorldEvent::BlockDamaged { pos, amount: 1, power: 200, hitter } if *pos == block && *hitter == prophet.entity));
    assert!(pulses(&worn.map(|(s, _)| s - born).collect::<Vec<f32>>()));
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step PG1): a Vengeful Pinata God at
/// 90 %, its Confetti Breath alone, a made-up SpellDamage of 4. Tagged `norotate`, Bob its target
/// 3 blocks behind it and Alice 4 ahead, both standing: its use tells slot 0 and puts
/// MovementSpeed × 0.5 on its sheet in one tick. Alice takes 0.75 × 4 at every other of its 8
/// ticks, 1.1 s to 2.3 s, the rest in her hit window (step B4), in the mob's form, pushed away
/// from it: its wedge at its posed `VFX_mouth`, turned by the bone, holds her column's axis at
/// each, where one turned by its yaw alone passes over her at 7 of the 8 (FACT, the probe). Bob
/// takes nothing, and the mod comes off at its
/// `stop_fire`, 2.533 s, with no ninth tick. Free to turn, Alice circling it 8 out at 1 rad/s: its
/// yaw holds from its `rotate_off` at 0.2 s to its `rotate_on` at 2.633 s, and it stands from its
/// `movespeed_0` at 0.133 s to its `movespeed_100` at 2.7 s, past its use's end (C8), then walks
/// at its speed, MovementSpeed 68's 6.8.
#[test]
fn a_titans_breath_ticks_down_from_its_mouth_and_its_keys_hold_it_past_its_end() {
    use std::sync::Arc;
    use trove_world::HitKind;
    use trove_world::combat::{CombatStats, OUTGOING_DAMAGE, SPELL_DAMAGE};
    use trove_world::mobs::{angle_between, yaw_to};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let accounts = [t.account("Alice"), t.account("Bob")];
    let [alice, bob] =
        [1, 2].map(|n| crate::common::joined_entity(&t.join(n, accounts[n as usize - 1]), n));
    let put = |t: &mut Harness, session, [x, y, z]: [f32; 3], way| {
        let at = Position::new(x, y, z);
        (t.registry)
            .move_player(SessionId(session), at, Rotation::default(), way)
            .unwrap();
    };
    // `n` blocks from `at` along the bearing `way`.
    let off = |[x, y, z]: [f32; 3], way: f32, n: f32| [x + n * way.sin(), y, z + n * way.cos()];
    // A Pinata God tagged `tags` drawing only its breath, its every sequence on the engine.
    let titan = |t: &mut Harness, tags: &[&str], now| {
        let (_, mut seed) =
            (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
        seed.health = Some(seed.max_health * 0.9);
        let mut stats: [f32; trove_world::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        (stats[SPELL_DAMAGE], stats[OUTGOING_DAMAGE]) = (4.0, 1.0);
        seed.stats = CombatStats::from_values(stats);
        seed.tags.extend(tags.iter().map(|tag| (*tag).to_owned()));
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for (index, sequence) in plan.sequences.iter_mut().enumerate() {
            assert!(sequence.moves.iter().all(|mv| mv.engine));
            sequence.weight *= u32::from(index == 0);
        }
        seed.plan = Some(Arc::new(plan));
        (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone()
    };
    let (tick, start) = (TICK.as_secs_f32(), Instant::now());
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let mut now = start;
    let god = titan(&mut t, &["norotate"], now);
    let (feet, yaw) = (god.position, god.yaw);
    let (her, him) = (off(feet, yaw, 4.0), off(feet, yaw, -3.0));
    put(&mut t, 1, her, [0.0; 3]);
    put(&mut t, 2, him, [0.0; 3]);
    // Each event to 3 s from its use, at seconds from it.
    let used_by = |e: &WorldEvent, god: EntityId| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == god);
    let (mut used, mut seen) = (None::<Instant>, Vec::new());
    while used.is_none_or(|from| now - from < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(10), "no breath");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        used = used.or(events.iter().any(|e| used_by(e, god.entity)).then_some(now));
        let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
    }
    // Its f14's ×0.5 on and off, by its key: its keys' `movespeed` slows come and go beside it.
    let changes = seen.iter().filter_map(|(s, e)| match e {
        WorldEvent::MobSheetChanged { mob, change } if *s >= 0.0 && *mob == god.entity => {
            Some((*s, change))
        }
        _ => None,
    });
    let half = |m: &trove_world::mobs::sheet::MobModifier| {
        m.modifier.stat == 8 && m.modifier.amount == 0.5
    };
    let halves: Vec<(f32, u64)> = (changes.clone())
        .flat_map(|(s, change)| change.added.iter().map(move |(key, m)| (s, *key, m)))
        .filter(|(.., m)| half(m))
        .map(|(s, key, _)| (s, key))
        .collect();
    let [(0.0, key)] = halves[..] else {
        panic!("{halves:?}")
    };
    let ends: Vec<f32> = changes
        .filter(|(_, change)| change.removed.contains(&key))
        .map(|(s, _)| s)
        .collect();
    assert!(matches!(ends[..], [s] if late(s, 2.533)), "{ends:?}");
    // Its hits on `who`: when, and whether in its form and amount, pushed away from it.
    let hurt = |who| -> Vec<(f32, bool)> {
        let hits = seen.iter().filter_map(|(s, e)| match e {
            WorldEvent::PlayerHurt { victim, .. } if *victim == who => Some((*s,
                matches!(e, WorldEvent::PlayerHurt { attacker, kind: HitKind::Mob, amount, push: Some([px, _, pz]), .. }
                    if *attacker == god.entity && *amount == 0.75 * 4.0
                    && px * (her[0] - feet[0]) + pz * (her[2] - feet[2]) > 0.0),
            )),
            _ => None,
        });
        hits.collect()
    };
    let on_her = hurt(alice);
    assert_eq!(on_her.len(), 4, "{on_her:?}");
    for (k, (at, ok)) in on_her.iter().enumerate() {
        assert!(*ok && late(*at, 1.1 + 0.4 * k as f32), "{on_her:?}");
    }
    assert!(hurt(bob).is_empty(), "{:?}", hurt(bob));
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    // Free to turn, Bob gone far off and Alice circling it: at each tick from its use, its yaw,
    // how far that is off her, and its speed when told.
    let god = titan(&mut t, &[], now);
    put(&mut t, 2, off(god.position, god.yaw, -60.0), [0.0; 3]);
    let (mut place, mut angle, mut yaw) = ((god.position, [0.0; 3], now), god.yaw, god.yaw);
    let (mut used, mut seen, god) = (None::<Instant>, Vec::new(), god.entity);
    while used.is_none_or(|from| now - from < Duration::from_secs(3)) {
        assert!(now - start < Duration::from_secs(25), "no breath");
        let ((at, [vx, _, vz], _), secs) = (place, (now - place.2).as_secs_f32());
        let at = [at[0] + vx * secs, at[1], at[2] + vz * secs];
        angle += tick;
        let her = off(at, angle, 8.0);
        put(&mut t, 1, her, [8.0 * angle.cos(), 0.0, -8.0 * angle.sin()]);
        now += TICK;
        let mut speed = None;
        for event in to(&t.registry.tick(now), 1) {
            used = used.or(used_by(&event, god).then_some(now));
            match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    yaw: to,
                    ..
                } if mob == god => {
                    speed = Some(velocity[0].hypot(velocity[2]));
                    (place, yaw) = ((position, velocity, now), to);
                }
                WorldEvent::MobTurned { mob, yaw: to } if mob == god => yaw = to,
                _ => {}
            }
        }
        let s = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.push((s, yaw, angle_between(yaw, yaw_to(at, her)), speed));
    }
    let within = |from: f32, to: f32| seen.iter().filter(move |(s, ..)| (from..to).contains(s));
    assert!(within(0.0, 0.2).all(|(_, _, off, _)| *off < 0.3));
    let held: Vec<f32> = within(0.2 + 2.0 * tick, 2.633)
        .map(|(_, yaw, ..)| *yaw)
        .collect();
    assert!(held.iter().all(|yaw| *yaw == held[0]), "{held:?}");
    assert!(within(0.2 + 2.0 * tick, 2.633).any(|(_, _, off, _)| *off > 1.0));
    assert!(within(2.633 + 2.0 * tick, 3.0).all(|(_, _, off, _)| *off < 0.3));
    let paces =
        |from: f32, to: f32| within(from, to).filter_map(|(s, .., speed)| Some((*s, (*speed)?)));
    assert!(paces(0.133 + tick, 2.7).all(|(_, speed)| speed == 0.0));
    let walks = paces(0.2, 3.0).find(|(_, speed)| *speed > 0.0);
    let full = tuning().ai.chase_speed();
    assert!(
        walks.is_some_and(|(s, speed)| late(s, 2.7 + tick) && (speed - full).abs() < 1e-3),
        "{walks:?}"
    );
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step PG2): a Vengeful Pinata God,
/// never drawing or turning, hit by made-up bullets that take shares of its most health. The one
/// that takes it to 95.5 % takes off its three muzzle parts in list order at the next tick (step
/// T3), each with its rig piece (keys 13 to 15), its rig left with 23 of its 26. At 50 % a bullet
/// from its right that ends 0.25 short of the rest centre of its front-right foot's sphere hits and
/// takes it to 46 %, so that foot comes off, sphere and all: the same bullet then misses. A player
/// who comes now is shown its birth, then the 13 parts it lost as they are. Its killing hit comes
/// before its last two parts. A second one born at its foot's 47 % keeps the foot.
#[test]
fn a_titans_parts_come_off_below_their_shares_with_their_shapes_and_a_later_player_sees_them_gone()
{
    use std::sync::Arc;
    use trove_content::tables::*;
    use trove_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    // Straight bullets of 10 blocks a second, each of a share of its most health and a life.
    let shots = [(0.045, 1.0), (0.455, 1.0), (0.04, 0.225), (1.0, 1.0)];
    let path = |(share, life): (f32, f32)| format!("abilities/test/bullet_{share}_{life}");
    let bullet = |shot: (f32, f32)| {
        let mut projectile = Projectile::default();
        projectile.hit.hit.health_share = shot.0;
        projectile.hit.hit.damage_type = 0;
        let (projectile, gravity) = (Some(projectile), Some(0.0));
        let (path, components) = (path(shot), vec![0x2E, 0xAE]);
        let bullet = Prefab {
            path,
            components,
            gravity,
            projectile,
            ..Default::default()
        };
        let kind = UseKind::Shooter(Shooter {
            speed: 10.0,
            life: shot.1,
            bullets: vec![bullet.path.clone()],
            ..Shooter::default()
        });
        let (path, components) = (format!("{}_shooter", bullet.path), vec![0xBA]);
        (
            bullet,
            AbilityUse {
                path,
                components,
                kind,
                ..AbilityUse::default()
            },
        )
    };
    let (bullets, uses): (Vec<_>, Vec<_>) = shots.into_iter().map(bullet).unzip();
    // Its waves left out (step PG3), so that no minion meets the bullets.
    let waveless = content
        .prefabs
        .iter()
        .cloned()
        .map(|prefab| match prefab.path.as_str() {
            "npc/shadowtitan/pinatagod" => Prefab {
                at_spawn: None,
                ..prefab
            },
            _ => prefab,
        });
    let prefabs = Prefabs::from_prefabs(waveless.chain(bullets));
    let uses = AbilityUses::from_uses(uses).with_readiness(&prefabs);
    let content = Arc::new(content.with_prefabs(prefabs).with_abilities(uses));
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let mut alice = PlayerSeed::new(t.account("Alice"));
    alice.base_stats[27] = 1.0;
    t.registry
        .join_hub(&mut t.store, SessionId(1), alice)
        .unwrap();
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences
        .iter_mut()
        .for_each(|sequence| sequence.weight = 0);
    (seed.plan, seed.tags) = (Some(Arc::new(plan)), vec!["norotate".into()]);
    let mut now = Instant::now();
    let god = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
    // Its frame: x to its left, y up, z ahead. Alice stands within its reach, so it holds.
    let ([fx, fy, fz], (sin, cos)) = (god.position, god.yaw.sin_cos());
    let way = |[x, y, z]: [f32; 3]| [x * cos + z * sin, y, z * cos - x * sin];
    let place = |at| {
        let [x, y, z] = way(at);
        Position::new(fx + x, fy + y, fz + z)
    };
    let still = Rotation::default();
    (t.registry)
        .move_player(SessionId(1), place([0.0, 2.5, 0.0]), still, [0.0; 3])
        .unwrap();
    // Alice shoots `shot` from `from` along `along`: the events of the tick of its hit and the
    // next, or of the last when it hits nothing.
    let mut counter = 0i64;
    let hit = |told: &[WorldEvent]| {
        told.iter()
            .any(|event| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == god.entity))
    };
    let mut shoot = |t: &mut Harness, shot, from, along, now: &mut Instant| {
        counter += 1;
        let (path, item) = (format!("{}_shooter", path(shot)), counter as u64);
        let begin = AbilityInput::Begin {
            item,
            counter,
            path,
            hit: ShotHit::Full,
        };
        let (origin, direction) = (place(from), way(along));
        let origin = [origin.x, origin.y, origin.z];
        let shot = AbilityInput::Shot {
            counter,
            origin,
            direction,
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), begin, *now), 1);
        told.extend(to(&t.registry.ability_input(SessionId(1), shot, *now), 1));
        assert!(!hit(&told), "a hit at the shot");
        for _ in 0..30 {
            *now += TICK;
            told = to(&t.registry.tick(*now), 1);
            if hit(&told) {
                *now += TICK;
                told.extend(to(&t.registry.tick(*now), 1));
                break;
            }
        }
        told
    };
    // The parts each tells: their indices, the pieces left, and whether they come off now.
    let lost = |told: &[WorldEvent]| -> Vec<(Vec<usize>, usize, bool)> {
        let lost = told.iter().filter_map(|event| match event {
            WorldEvent::MobPartsLost {
                mob,
                parts,
                entries: 15,
                pieces,
                now,
                ..
            } if *mob == god.entity => Some((
                parts.iter().map(|(index, _)| *index).collect(),
                *pieces,
                *now,
            )),
            _ => None,
        });
        lost.collect()
    };
    let (ahead, back) = ([0.0, 3.5, 5.1], [0.0, 0.0, -1.0]);
    let told = shoot(&mut t, shots[0], ahead, back, &mut now);
    assert!(
        hit(&told) && lost(&told) == [(vec![0, 1, 2], 23, true)],
        "{told:?}"
    );
    let muzzle = told.iter().find_map(|event| match event {
        WorldEvent::MobPartsLost { parts, .. } => Some(parts.clone()),
        _ => None,
    });
    let piece = |(_, part): (usize, PartEntry)| {
        let piece = part.piece.unwrap();
        (part.attach, piece.key, piece.model)
    };
    let muzzle: Vec<_> = muzzle.unwrap().into_iter().map(piece).collect();
    let want = [
        ("AP_muzzle_L", 13, "muzzle_L"),
        ("AP_muzzle_R", 14, "muzzle_R"),
        ("AP_ring", 15, "muzzle_ring"),
    ];
    let model = |model| format!("C_M_boss_pinatagod_shadow_{model}");
    assert_eq!(muzzle, want.map(|(at, key, m)| (at.into(), key, model(m))));
    let told = shoot(&mut t, shots[1], ahead, back, &mut now);
    assert!(hit(&told) && lost(&told) == [((3..12).collect(), 14, true)]);
    // At its front-right foot from its right.
    let (foot, leftward) = ([-3.25, 0.375, 1.176], [1.0, 0.0, 0.0]);
    let told = shoot(&mut t, shots[2], foot, leftward, &mut now);
    assert!(hit(&told) && lost(&told) == [(vec![12], 13, true)]);
    let told = shoot(&mut t, shots[2], foot, leftward, &mut now);
    assert!(!hit(&told) && lost(&told).is_empty(), "{told:?}");
    // Bob comes now: its birth, then its parts as they are.
    let bob = t.account("Bob");
    t.join(2, bob);
    let shown = to(&t.registry.show_mobs(SessionId(2), now).unwrap(), 2);
    let first = |told: &[WorldEvent], kind| {
        let kind_of = |event: &WorldEvent| match event {
            WorldEvent::MobSpawned(_) => 0,
            WorldEvent::MobHit { died: true, .. } => 1,
            WorldEvent::MobPartsLost { .. } => 2,
            _ => 3,
        };
        told.iter().position(|event| kind_of(event) == kind)
    };
    assert!(first(&shown, 0).is_some() && first(&shown, 0) < first(&shown, 2));
    assert_eq!(lost(&shown), [((0..13).collect(), 13, false)]);
    let told = shoot(&mut t, shots[3], ahead, back, &mut now);
    assert!(
        first(&told, 1).is_some() && first(&told, 1) < first(&told, 2),
        "{told:?}"
    );
    assert_eq!(lost(&told), [(vec![13, 14], 11, true)]);
    // A second, born at 47 of a most of 100, sheds the 12 parts above that at its first tick; its
    // front-right foot's share is that, so it stays.
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    (seed.max_health, seed.health) = (100.0, Some(47.0));
    let other = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].entity;
    now += TICK;
    let told = to(&t.registry.tick(now), 1);
    let shed = told.into_iter().find_map(|event| match event {
        WorldEvent::MobPartsLost { mob, parts, .. } if mob == other => {
            Some(Vec::from_iter(parts.into_iter().map(|(index, _)| index)))
        }
        _ => None,
    });
    assert_eq!(shed, Some((0..12).collect()));
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step PG3): a Vengeful Pinata God
/// drawing nothing, Alice 3 blocks behind it hitting it for shares of its most. Her hit to 93 %
/// brings, at the next tick, wave 1, then takes its `AP_panel_R_01` off (step T3): 4 Primordial
/// Pinmen at that posed panel, owned by it, tagged `nokillcredit`, whole at its level (Shadow Tower
/// step T7B), facing 0°, 90° or 180° (Shadow Titans step B5), each thrown 25° to 65° to its left. A hit to 92 %
/// brings none, one to 85 % waves 2 and 3. A pinman's swipe puts its × 0.5 on its sheet from its
/// use to 0.433 s, walking at half its pace (C11). A second, hit to 93 % and killed before the next
/// tick, brings none; a third, born at 35 %, none until a hit takes it to 32.5 % (wave 14), and its
/// killing hit none.
#[test]
fn a_titans_waves_burst_from_its_holes_as_hits_take_its_health_past_their_shares() {
    use std::f32::consts::{PI, TAU};
    use std::sync::Arc;
    use trove_content::tables::{DamageInfo, Readiness};
    use trove_world::mobs::{MobRank, angle_between};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content =
        crate::common::uncrowded(&install, "npc/shadowtitan/pinatagod_minion_pinman_basic");
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let (creature, tick) = ("npc/shadowtitan/pinatagod", TICK.as_secs_f32());
    let still = Rotation::default();
    // A Pinata God at `share` drawing nothing, Alice `behind` it.
    let put = |t: &mut Harness, god: &MobView, behind: f32| {
        let ([x, y, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
        let at = Position::new(x - behind * sin, y, z - behind * cos);
        (t.registry.move_player(SessionId(1), at, still, [0.0; 3])).unwrap();
    };
    let titan = |t: &mut Harness, share: f64, now| {
        let (_, mut seed) =
            (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
        seed.health = Some(seed.max_health * share);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        plan.sequences.iter_mut().for_each(|s| s.weight = 0);
        (seed.plan, seed.tags) = (Some(Arc::new(plan)), vec!["norotate".into()]);
        let god = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
        put(t, &god, 3.0);
        god
    };
    // Alice's hit of `share` of its most, a kill at 1, and what it tells her.
    let strike = |t: &mut Harness, share: f32, now| {
        let mut blow = DamageInfo::DEFAULT;
        (blow.health_share, blow.damage_type) = (share, 0);
        blow.flat = if share == 1.0 { 1_000_000_000 } else { 0 };
        let hits = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
        let hits = hits.unwrap();
        assert!(hits.hits >= 1);
        to(&hits.events, 1)
    };
    // A hit and its events, then the next tick's births by kind and its events.
    let hit = |t: &mut Harness, share: f32, now: &mut Instant| {
        let struck = strike(t, share, *now);
        *now += TICK;
        let told = to(&t.registry.tick(*now), 1);
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(view.clone()),
            _ => None,
        });
        let mut born: Vec<MobView> = born.collect();
        born.sort_by(|a, b| a.kind.cmp(&b.kind));
        (born, struck, told)
    };
    let kinds = |born: &[MobView]| Vec::from_iter(born.iter().map(|view| view.kind.clone()));
    let mut now = Instant::now();
    let god = titan(&mut t, 1.0, now);
    let (wave, struck, told) = hit(&mut t, 0.07, &mut now);
    // The next tick brings its wave's births, then its panel off (step T3).
    let panel_off = |event: &WorldEvent| {
        matches!(event, WorldEvent::MobPartsLost { mob, parts, .. }
            if *mob == god.entity && parts.iter().any(|(index, _)| *index == 3))
    };
    let birth = |event: &WorldEvent| matches!(event, WorldEvent::MobSpawned(_));
    assert!(!struck.iter().any(panel_off) && !struck.iter().any(birth));
    let off = told.iter().position(panel_off);
    assert!(
        off.is_some_and(|off| told.iter().rposition(birth) < Some(off)),
        "{told:?}"
    );
    assert_eq!(kinds(&wave), ["primordial_pinman"; 4]);
    // Where its idle loop holds the panel, at each 1/60 s.
    let idle = content.keys.get(creature, "idle").unwrap();
    let scale = content.prefabs.get(creature).and_then(|p| p.scale).unwrap();
    let ([fx, fy, fz], (sin, cos)) = (god.position, god.yaw.sin_cos());
    let frames = (idle.clips.iter().map(|clip| clip.duration).sum::<f32>() * 60.0) as usize;
    let poses = (0..frames).filter_map(|n| idle.pose("AP_panel_R_01", n as f32 / 60.0));
    let panel: Vec<[f32; 3]> = (poses.map(|pose| {
        let [x, y, z] = pose.position.map(|axis| axis * scale);
        [fx + x * cos + z * sin, fy + y, fz + z * cos - x * sin]
    }))
    .collect();
    let minion = "npc/shadowtitan/pinatagod_minion_pinman_basic";
    let kind = (content.data).by_prefab(minion).unwrap();
    let level = u8::try_from(god.level.unwrap()).unwrap();
    let whole = (content.mob_seed(kind, level, MobRank::Normal)).max_health;
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
    for view in &wave {
        let turns = [0.0, PI / 2.0, -PI];
        let turned = turns
            .iter()
            .any(|&turn| angle_between(view.yaw, turn) < 1e-4);
        let posed = |at: &[f32; 3]| gap(view.position, *at) < 0.02 && turned;
        let healed =
            |e: &WorldEvent| matches!(e, WorldEvent::MobHealth { mob, .. } if *mob == view.entity);
        let owned = view.owner == Some(god.entity) && view.max_health == whole;
        let tagged = view.tags.iter().any(|tag| tag == "nokillcredit");
        let posed = panel.iter().any(posed) && !told.iter().any(healed);
        assert!(owned && tagged && posed, "{view:?}");
    }
    let mut seen: Vec<(f32, WorldEvent)> = told.into_iter().map(|event| (0.0, event)).collect();
    let (born, _, told) = hit(&mut t, 0.01, &mut now);
    assert!(born.is_empty());
    seen.extend(told.into_iter().map(|event| (tick, event)));
    let (born, _, told) = hit(&mut t, 0.07, &mut now);
    let both = [["autumn_pinman"; 4], ["winter_pinman"; 4]].concat();
    assert_eq!(kinds(&born), both);
    seen.extend(told.into_iter().map(|event| (2.0 * tick, event)));
    // The fight on, every event at seconds from wave 1, to 0.5 s past a pinman's first swipe, at
    // which Alice steps 3 blocks further off so that it walks.
    let (start, ids) = (
        now - 2 * TICK,
        Vec::from_iter(wave.iter().map(|v| v.entity)),
    );
    let swiped = |seen: &[(f32, WorldEvent)]| {
        seen.iter().find_map(|(at, event)| match event {
            WorldEvent::MobAttack { mob, slot: 0, .. } if ids.contains(mob) => Some((*at, *mob)),
            _ => None,
        })
    };
    while swiped(&seen).is_none_or(|(at, _)| seen.last().unwrap().0 < at + 0.5) {
        assert!(now - start < Duration::from_secs(10), "no swipe");
        if swiped(&seen).is_some_and(|(at, _)| at == seen.last().unwrap().0) {
            put(&mut t, &god, 6.0);
        }
        now += TICK;
        let (at, told) = ((now - start).as_secs_f32(), to(&t.registry.tick(now), 1));
        seen.extend(told.into_iter().map(|event| (at, event)));
    }
    // Each one's first velocity told, a tick after its throw: 25° to 65° to the Titan's left, of
    // the bone's turn within 0.2, and k√3 long at its birth, k in [5, 8].
    let gravity = content.prefabs.get(minion).and_then(|p| p.gravity).unwrap();
    for id in &ids {
        let thrown = seen.iter().find_map(|(_, event)| match event {
            WorldEvent::MobVelocity { mob, velocity } if mob == id => Some(*velocity),
            _ => None,
        });
        let [vx, vy, vz] = thrown.unwrap();
        let left = (vx.atan2(vz) - god.yaw + PI).rem_euclid(TAU) - PI;
        let k = vx.hypot(vz).hypot(vy - gravity * tick) / 3f32.sqrt();
        let (low, high) = (25f32.to_radians() - 0.2, 65f32.to_radians() + 0.2);
        assert!((low..=high).contains(&left) && (5.0..=8.0).contains(&k));
    }
    // The swipe's slow on its sheet, told at its use and off at 0.433 s; its pace then and after.
    let (at, pinman) = swiped(&seen).unwrap();
    let speed = (wave.iter().find(|view| view.entity == pinman)).map_or(0.0, |v| v.speed) * 0.1;
    let sheet = |e: &WorldEvent, on: bool| {
        matches!(e, WorldEvent::MobSheetChanged { mob, change } if *mob == pinman
            && change.added.iter().any(|(_, m)| m.modifier.stat == 8 && m.modifier.amount == 0.5)
                == on)
    };
    let told = |on: bool| -> Vec<f32> {
        let told = seen.iter().filter(|(_, event)| sheet(event, on));
        told.map(|(s, _)| *s).collect()
    };
    let late = |s: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(s - due));
    assert!(told(true) == [at] && matches!(told(false)[..], [off] if late(off, at + 0.433)));
    let paces = |from: f32, to: f32| -> Vec<f32> {
        let moved = seen.iter().filter_map(|(s, event)| match event {
            WorldEvent::MobMoved { mob, velocity, .. } if *mob == pinman => Some((*s, *velocity)),
            _ => None,
        });
        let moved = moved.filter(|(s, _)| (from..to).contains(s));
        moved.map(|(_, [x, _, z])| x.hypot(z)).collect()
    };
    let (slowed, after) = (paces(at, at + 0.433), paces(at + 0.433, f32::MAX));
    let half = slowed.iter().all(|pace| (pace - 0.5 * speed).abs() < 1e-2);
    let whole = matches!(after[..], [pace, ..] if (pace - speed).abs() < 1e-2);
    assert!(!slowed.is_empty() && half && whole, "{slowed:?} {after:?}");
    // A hit and a kill in one tick bring none; nor does a birth below shares, nor its kill.
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    titan(&mut t, 1.0, now);
    strike(&mut t, 0.07, now);
    assert!(hit(&mut t, 1.0, &mut now).0.is_empty());
    t.registry.despawn_mobs(SessionId(1), now).unwrap();
    titan(&mut t, 0.35, now);
    assert!(hit(&mut t, 0.005, &mut now).0.is_empty());
    let wave = "autumn_pinman autumn_pinman primordial_pinman spring_pinman".split(' ');
    assert_eq!(kinds(&hit(&mut t, 0.02, &mut now).0), Vec::from_iter(wave));
    assert!(hit(&mut t, 1.0, &mut now).0.is_empty());
    // A player's chain of an f3 trigger runs too (faetrickster step FT1).
    let tier1 = "abilities/subclass/adventurer/adventurer_effect_tier1";
    assert!(Readiness::of_chain(tier1, &content.prefabs).chain_ready());
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step PG4): the first Primordial
/// Pinman of a Pinata God's wave 1 runs at Alice, 9 blocks behind the Pinata God once her hit
/// brings the wave, and slams on its way, walking its slam at 30 % (its `movespeed_30`). It holds
/// within its reach of 2 (`meleeBasic` f1) of her standing and closes to √0.7 × 2 on her walking
/// off at 3.
/// Led past its leash of 30 from where it took her, in the air at its throw (Shadow Titans step
/// B5), it walks back there, stands there on the ground, and takes her anew.
#[test]
fn a_titans_pinman_holds_at_its_reach_closes_on_a_walker_and_walks_back_from_its_leash() {
    use std::sync::Arc;
    use trove_content::tables::DamageInfo;
    use trove_world::mobs::{angle_between, yaw_to};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content =
        crate::common::uncrowded(&install, "npc/shadowtitan/pinatagod_minion_pinman_basic");
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences.iter_mut().for_each(|s| s.weight = 0);
    (seed.plan, seed.tags) = (Some(Arc::new(plan)), vec!["norotate".into()]);
    let (start, tick) = (Instant::now(), TICK.as_secs_f32());
    let god = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    let ([x, ground, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
    // Alice `n` behind it, walking further off at `pace`.
    let put = |t: &mut Harness, n: f32, pace: f32| {
        let at = Position::new(x - n * sin, ground, z - n * cos);
        let (still, way) = (Rotation::default(), [-pace * sin, 0.0, -pace * cos]);
        (t.registry.move_player(SessionId(1), at, still, way)).unwrap();
        at.to_array()
    };
    put(&mut t, 3.0, 0.0);
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.07, 0);
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), start, &|_| true);
    assert!(struck.unwrap().hits >= 1);
    // So far off, the slam's gate finds her first, on its way (Shadow Titans step T3): one begun
    // standing holds its turn from its `rotate_off` at 0 s and stands (OBSERVED 103-463 capture
    // 2026-11-14: the slams began 1.0 to 8.4 blocks from the player).
    let mut her = put(&mut t, 9.0, 0.0);
    // Each tick: the seconds since, Alice, where the pinman is as a client reckons it on the ground
    // (where it was told last, along its velocity since), and its move told; its aggros and slams.
    let (mut now, mut pinman, mut seen) = (start, None, Vec::new());
    let (mut taken, mut slams, mut gave_up) = (Vec::new(), Vec::new(), None);
    let (mut moved, mut speed) = (([0.0; 3], [0.0; 3], start), 0.0);
    let reckon = |(at, v, from): ([f32; 3], [f32; 3], Instant), now: Instant| -> [f32; 3] {
        std::array::from_fn(|k| at[k] + v[k] * (now - from).as_secs_f32())
    };
    while gave_up.is_none() || taken.len() < 2 {
        assert!(now - start < Duration::from_secs(50), "no second aggro");
        now += TICK;
        let (s, mut told) = ((now - start).as_secs_f32() - tick, None);
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobSpawned(view)
                    if pinman.is_none() && view.owner == Some(god.entity) =>
                {
                    (pinman, speed) = (Some(view.entity), view.speed * 0.1);
                    moved = (view.position, view.velocity, now);
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if Some(mob) == pinman => {
                    (moved, told) = ((position, velocity, now), Some((position, velocity)));
                }
                WorldEvent::MobVelocity { mob, velocity } if Some(mob) == pinman => {
                    moved = (reckon(moved, now), velocity, now);
                }
                WorldEvent::MobAttack { mob, slot: 1, .. } if Some(mob) == pinman => slams.push(s),
                WorldEvent::MobState { mob, state } if Some(mob) == pinman => match state {
                    MobState::GiveUp => gave_up = gave_up.or(Some(s)),
                    MobState::Chase { .. } => taken.push(seen.len()),
                    _ => {}
                },
                _ => {}
            }
        }
        seen.push((s, her, reckon(moved, now), told));
        if s >= 6.0 {
            let n = 9.0 + 3.0 * (gave_up.unwrap_or(s) - 6.0);
            her = put(&mut t, n, if gave_up.is_none() { 3.0 } else { 0.0 });
        }
    }
    let (gave_up, pace) = (gave_up.unwrap(), |v: [f32; 3]| v[0].hypot(v[2]));
    let moves = |from: f32, to: f32| {
        let told = seen.iter().filter(move |(s, ..)| (from..to).contains(s));
        told.filter_map(|&(s, her, _, told)| told.map(|(at, v)| (s, her, at, v)))
    };
    // Alice standing, it stands within 2 of her; her walking off, every stop is within 1.673.
    let (_, her, at, _) = seen.iter().find(|(s, ..)| *s >= 6.0).unwrap();
    let held = moves(4.5, 6.0).all(|(.., v)| pace(v) == 0.0);
    assert!(held && (1.7..=2.0).contains(&distance(*at, *her)));
    let stops = moves(7.0, gave_up).filter(|(.., v)| pace(*v) == 0.0);
    let stops: Vec<f32> = stops.map(|(_, her, at, _)| distance(at, her)).collect();
    let closes = stops.iter().all(|&away| away <= 1.674);
    assert!(stops.len() >= 3 && closes, "{stops:?}");
    // Its slams walk at 30 % from their `movespeed_30` to their `movespeed_100`.
    let slams = slams.iter().filter(|&&s| s < gave_up);
    let slowed = slams.flat_map(|s| moves(s + 0.5 * tick, (s + 1.567 - 0.5 * tick).min(gave_up)));
    let slowed: Vec<f32> = slowed.map(|(.., v)| pace(v)).filter(|&v| v > 0.0).collect();
    let thirty = slowed.iter().all(|v| (v - 0.3 * speed).abs() < 1e-2);
    assert!(!slowed.is_empty() && thirty, "{slowed:?}");
    // Past 30 from where it took her, it walks straight back there, at its walk once a slam is
    // over, and stands there on the ground; then it takes her anew.
    let (home, walk) = (seen[taken[0]].2, content.data.tuning().ai.walk_slow * speed);
    let left = seen.iter().find(|(s, ..)| *s == gave_up).unwrap().2;
    let back = moves(gave_up, f32::MAX).find(|(.., v)| pace(*v) == 0.0);
    let (back, _, stop, _) = back.unwrap();
    let way: Vec<_> = moves(gave_up, back).map(|(_, _, at, v)| (at, v)).collect();
    let off = |&(at, v): &([f32; 3], [f32; 3])| angle_between(v[0].atan2(v[2]), yaw_to(at, home));
    let walks = (pace(way.last().unwrap().1) - walk).abs() < 1e-2;
    let homeward = way.iter().all(|m| off(m) < 1e-2) && walks;
    assert!(
        (30.0..30.3).contains(&distance(left, home)) && homeward,
        "{way:?}"
    );
    let ground_there = distance(stop, home) < 1e-3 && (stop[1] - ground).abs() < 1e-3;
    assert!(ground_there && seen[taken[1]].0 > back, "{stop:?} {home:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step T3): the pinmen of a Pinata
/// God's wave 1, chasing Alice 3 blocks behind it, draw their next use their 0x56 f3, 1.3 s, after
/// their last use ends, a slam's 1.6 s or a swipe's 0.433 s on, and never sooner (`meleeBasic`;
/// OBSERVED 103-463 capture 2026-11-14: slam to slam 3.04 s, swipe to slam 1.66 s).
#[test]
fn a_titans_pinmen_draw_their_period_after_their_last_use_ends() {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use trove_content::tables::DamageInfo;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let pinman = "npc/shadowtitan/pinatagod_minion_pinman_basic";
    let content = crate::common::uncrowded(&install, pinman);
    let kind = &content.mob_kinds[&content.data.by_prefab(pinman).unwrap()];
    let plan = kind.zone_plan.as_ref().unwrap();
    let moves = plan.sequences.iter().flat_map(|sequence| &sequence.moves);
    let lasts: BTreeMap<u8, f32> = moves.map(|mv| (mv.slot, mv.lasts.as_secs_f32())).collect();
    let (period, tick) = (plan.action, TICK.as_secs_f32());
    assert!(
        (period - 1.3).abs() < 1e-6 && (lasts[&1] - 1.6).abs() < 1e-3,
        "{lasts:?}"
    );
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut god_plan = (**seed.plan.as_ref().unwrap()).clone();
    god_plan.sequences.iter_mut().for_each(|s| s.weight = 0);
    (seed.plan, seed.tags) = (Some(Arc::new(god_plan)), vec!["norotate".into()]);
    let start = Instant::now();
    let god = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    let ([x, y, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
    let behind = Position::new(x - 3.0 * sin, y, z - 3.0 * cos);
    let still = Rotation::default();
    (t.registry
        .move_player(SessionId(1), behind, still, [0.0; 3]))
    .unwrap();
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.07, 0);
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), start, &|_| true);
    assert!(struck.unwrap().hits >= 1);
    // Each pinman's uses: seconds and slot.
    let (mut now, mut uses) = (start, BTreeMap::<EntityId, Vec<(f32, u8)>>::new());
    let mut pinmen = Vec::new();
    while now - start < Duration::from_secs(12) {
        now += TICK;
        let at = (now - start).as_secs_f32();
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => {
                    pinmen.push(view.entity);
                }
                WorldEvent::MobAttack { mob, slot, .. } if pinmen.contains(&mob) => {
                    uses.entry(mob).or_default().push((at, slot));
                }
                _ => {}
            }
        }
    }
    // From each use's end to the next use: its period, or a retry or more later.
    let gaps = uses.values().flat_map(|used| used.windows(2));
    let gaps: Vec<(u8, f32)> = gaps
        .map(|w| (w[0].1, w[1].0 - w[0].0 - lasts[&w[0].1]))
        .collect();
    let late = |&(_, gap): &(u8, f32)| gap >= period - 1e-3;
    let on_time = |&(slot, gap): &(u8, f32)| slot == 1 && gap <= period + tick + 1e-3;
    assert!(gaps.len() >= 4 && gaps.iter().all(late), "{gaps:?}");
    assert!(gaps.iter().any(on_time), "{gaps:?}");
}

/// Shadow Tower step T7C, events only: a made-up Titan (a `meleeBoss` of `stay in combat` that
/// draws nothing, 0x56 f6 4 and f12 0.3) chases Alice, who steps 0.4 farther off each tick. Once
/// it is past 30 from where it took her, it is told idle with its walking slow at 0.3, and goes
/// after her no more, walking at 0.3 of its speed at most. With her 8 off, within its f6 + 10 but
/// past its f6, it takes no target for 20 s; at 3 off it takes her again.
#[test]
fn a_titan_led_past_its_leash_wanders_until_a_player_comes_within_its_f6() {
    use std::sync::Arc;
    use trove_world::mobs::{BossPlan, MobKind, Wander};
    let mut t = Harness::new();
    let account = t.account("Alice");
    let alice = crate::common::joined_entity(&t.join(1, account), 1);
    let (sight, pace) = (4.0, 0.3);
    let plan = BossPlan {
        sequences: Vec::new(),
        action: 2.0,
        search: sight + 10.0,
        retarget: Duration::from_secs(5),
        near: 0.0,
        back: 0.4,
        hold: 1.0,
        stays: true,
        throws: None,
        shoots: None,
        returns: false,
        from_end: false,
        roster: false,
        still: false,
        phases: None,
        wander: Some(Wander { sight, pace }),
    };
    let seed = fae();
    let kind = MobKind {
        attack: seed.attack.clone(),
        bounds: seed.bounds,
        gravity: seed.gravity,
        reach: seed.reach,
        moves: Vec::new(),
        plan: Some(Arc::new(plan)),
        zone_plan: None,
        prefab: Arc::default(),
        body: None,
        hit: None,
        walks: true,
    };
    let mut seed = seed.with_kind(&kind);
    seed.boss = true;
    let start = Instant::now();
    let titan = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    // Alice `away` along +x from a spot, standing; its chase speed is MovementSpeed × 0.1.
    let (speed, still) = (titan.speed * 0.1, Rotation::default());
    let put = |t: &mut Harness, [x, y, z]: [f32; 3], away: f32| {
        let at = Position::new(x + away, y, z);
        (t.registry.move_player(SessionId(1), at, still, [0.0; 3])).unwrap();
    };
    // Each tick: where it is as a client reckons it, its states, its paces and its slows told.
    let (mut now, mut moved) = (start, (titan.position, [0.0; 3], start));
    let reckon = |(at, v, from): ([f32; 3], [f32; 3], Instant), now: Instant| -> [f32; 3] {
        std::array::from_fn(|k| at[k] + v[k] * (now - from).as_secs_f32())
    };
    let mut step = |t: &mut Harness, now: &mut Instant| {
        *now += TICK;
        let (mut states, mut paces, mut slows) = (Vec::new(), Vec::new(), Vec::new());
        for event in to(&t.registry.tick(*now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                }
                | WorldEvent::MobPosition {
                    mob,
                    position,
                    velocity,
                    ..
                } if mob == titan.entity => {
                    moved = (position, velocity, *now);
                    paces.push(velocity[0].hypot(velocity[2]));
                }
                WorldEvent::MobVelocity { mob, velocity } if mob == titan.entity => {
                    moved = (reckon(moved, *now), velocity, *now);
                    paces.push(velocity[0].hypot(velocity[2]));
                }
                WorldEvent::MobState { mob, state } if mob == titan.entity => states.push(state),
                WorldEvent::MobPace { mob, slow, .. } if mob == titan.entity => slows.push(slow),
                _ => {}
            }
        }
        (reckon(moved, *now), states, paces, slows)
    };
    let (mut took, mut left, mut away) = (None, None, 3.0);
    while left.is_none() {
        assert!(now - start < Duration::from_secs(20), "no leash");
        put(&mut t, titan.position, away);
        away += 0.4;
        let (at, states, _, slows) = step(&mut t, &mut now);
        if states.contains(&MobState::Chase { target: alice }) {
            took = took.or(Some(at));
        }
        if states.contains(&MobState::Idle) {
            assert_eq!(slows, [Some(pace)]);
            left = Some(at);
        }
    }
    let past = distance(left.unwrap(), took.unwrap());
    assert!((30.0..30.5).contains(&past), "{past}");
    let (mut at, mut walks) = (left.unwrap(), Vec::new());
    let wandered = now;
    while now - wandered < Duration::from_secs(20) {
        put(&mut t, at, 8.0);
        let (here, states, paces, _) = step(&mut t, &mut now);
        assert!(states.is_empty(), "{states:?}");
        (at, walks) = (here, [walks, paces].concat());
    }
    let walked: Vec<f32> = walks.into_iter().filter(|&v| v > 0.0).collect();
    let wanders = walked.iter().all(|v| (v - pace * speed).abs() < 1e-3);
    assert!(!walked.is_empty() && wanders, "{walked:?}");
    put(&mut t, at, 3.0);
    let (_, states, _, _) = step(&mut t, &mut now);
    assert_eq!(states, [MobState::Chase { target: alice }]);
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step PG5): Alice's hit takes a
/// Pinata God from 48 % to 46.5 %: wave 11, two Shadow and two Winter Pinmen (`shooterBasic` {8,
/// 12, 10 s, 0.2}), crowding off, the Shadow ones' charge-up weighed 0 and their back-off chance
/// 1, the Winter ones' plain shot weighed 0. The first Winter one takes her 20 off, not 30 (0x56
/// f6 + 10), and its charge-ups walk at half its pace from their `movespeed_50` and stand from
/// their `movespeed_0` to their `movespeed_100`. The first Shadow one runs at her beyond 12, then
/// keeps 8 to 12 off at its walk (0x56 f13, 0.4); 10 s after its aggro it takes Bob, kept 6 off
/// it, and at its next pick walks away from him to 8 off. Each use sends one bullet.
#[test]
fn a_titans_pinfae_hang_back_back_off_retarget_and_fire_a_bullet_a_use() {
    use std::{collections::BTreeMap, f32::consts::FRAC_PI_2, sync::Arc};
    use trove_content::tables::DamageInfo;
    use trove_world::mobs::{angle_between, yaw_to};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let mut content = trove_world::WorldContent::from_install(&install, "en").unwrap();
    for (fae, unused) in [("shadow", 1), ("winter", 0)] {
        let prefab = format!("npc/shadowtitan/pinatagod_minion_pinfae_{fae}");
        let id = content.data.by_prefab(&prefab).unwrap();
        let kind = content.mob_kinds.get_mut(&id).unwrap();
        let mut plan = (**kind.zone_plan.as_ref().unwrap()).clone();
        plan.sequences[unused].weight = 0;
        if unused == 1 {
            plan.shoots.as_mut().unwrap().back_away = 1.0;
        }
        kind.zone_plan = Some(Arc::new(plan));
        let mut own = (*kind.prefab).clone();
        own.crowds = false;
        kind.prefab = Arc::new(own);
    }
    let content = Arc::new(content);
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name)).with_max_health(1e9);
        (t.registry.join_hub(&mut t.store, SessionId(session), seed)).unwrap();
    }
    let [alice, bob] = [1, 2].map(|n| t.hub().player(SessionId(n)).unwrap().entity);
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences.iter_mut().for_each(|s| s.weight = 0);
    (seed.plan, seed.tags) = (Some(Arc::new(plan)), vec!["norotate".into()]);
    seed.health = Some(seed.max_health * 0.48);
    let start = Instant::now();
    let god = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    // `n` off `a` along the yaw `y`, on the ground; Alice and Bob put there.
    let (ground, left) = (god.position[1], god.yaw + FRAC_PI_2);
    let off = |a: [f32; 3], y: f32, n: f32| [a[0] + n * y.sin(), ground, a[2] + n * y.cos()];
    let put = |t: &mut Harness, her: [f32; 3], him: [f32; 3]| {
        for (n, [x, y, z]) in [(1, her), (2, him)] {
            let (at, still) = (Position::new(x, y, z), Rotation::default());
            (t.registry.move_player(SessionId(n), at, still, [0.0; 3])).unwrap();
        }
    };
    let mut her = off(god.position, god.yaw, -3.0);
    let mut him = off(god.position, left, -100.0);
    put(&mut t, her, him);
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.015, 0);
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), start, &|_| true);
    assert!(struck.unwrap().hits >= 1);
    // From the wave's birth: the first Winter and Shadow ones as a client reckons them, the Shadow
    // one's moves with where Alice and Bob stood, the aggros, each mob's last use and its bullet.
    let (mut now, mut born, mut told, mut chased) =
        (start, None::<Instant>, Vec::new(), Vec::new());
    let (mut fae, mut moved, mut speed) = ([None; 2], [([0.0; 3], [0.0; 3], start); 2], 0.0);
    let (mut fired, mut uses) = (BTreeMap::new(), 0);
    // The Winter one's uses and moves: when, and at what velocity.
    let (mut charged, mut chilled) = (Vec::new(), Vec::new());
    let reckon = |(at, v, from): ([f32; 3], [f32; 3], Instant), now: Instant| -> [f32; 3] {
        std::array::from_fn(|k| at[k] + v[k] * (now - from).as_secs_f32())
    };
    while born.is_none_or(|born| now - born < Duration::from_secs(18)) {
        assert!(now - start < Duration::from_secs(30), "no wave");
        now += TICK;
        let s = born.map_or(0.0, |born| (now - born).as_secs_f32());
        for event in to(&t.registry.tick(now), 1) {
            let (mob, at, v) = match event {
                WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => {
                    born = born.or(Some(now));
                    let n = usize::from(view.kind == "shadow_pinman");
                    if fae[n].is_some() || !view.kind.ends_with("_pinman") {
                        continue;
                    }
                    (fae[n], speed) = (Some(view.entity), view.speed * 0.1);
                    (view.entity, Some(view.position), [0.0; 3])
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } => {
                    if Some(mob) == fae[1] {
                        told.push((s, position, velocity, her, him));
                    } else if Some(mob) == fae[0] {
                        chilled.push((s, velocity));
                    }
                    (mob, Some(position), velocity)
                }
                WorldEvent::MobVelocity { mob, velocity }
                | WorldEvent::MobPushed { mob, velocity } => (mob, None, velocity),
                WorldEvent::MobState { mob, state } => {
                    if let MobState::Chase { target } = state {
                        chased.push((s, mob, target));
                    }
                    continue;
                }
                // Each use sends one bullet before the next; the last may send it later.
                WorldEvent::MobAttack { mob, .. } => {
                    uses += 1;
                    if Some(mob) == fae[0] {
                        charged.push(s);
                    }
                    assert_ne!(fired.insert(mob, false), Some(false), "{s}");
                    continue;
                }
                WorldEvent::BulletFired { owner, .. } => {
                    assert_eq!(fired.insert(owner, true), Some(false), "{s}");
                    continue;
                }
                _ => continue,
            };
            if let Some(n) = fae.iter().position(|f| *f == Some(mob)) {
                moved[n] = (at.unwrap_or_else(|| reckon(moved[n], now)), v, now);
            }
        }
        // Alice 30 off the Winter one to 2 s, then 20 off it, then from 3 s 30 off the Titan; Bob
        // kept 6 off the Shadow one, away from her, from 8 s to 14 s.
        let [winter, shadow] = [0, 1].map(|n| reckon(moved[n], now));
        if born.is_none() || s >= 14.0 {
            continue;
        } else if s < 3.0 {
            her = off(winter, left, if s < 2.0 { 30.0 } else { 20.0 });
        } else if s < 8.0 {
            her = off(god.position, left, 30.0);
        } else {
            him = off(shadow, yaw_to(her, shadow), 6.0);
        }
        put(&mut t, her, him);
    }
    assert!(uses >= 10, "{uses}");
    let ([winter, shadow], walk) = (fae.map(Option::unwrap), 0.4 * speed);
    let taken = |of: EntityId| chased.iter().filter(move |c| c.1 == of);
    let (by, _, whom) = *taken(winter).next().unwrap();
    assert!((2.0..2.2).contains(&by) && whom == alice, "{by}");
    // Its charge-up's pace keys, each told at the think after the tick it fires: from its
    // `movespeed_50` at half its run or walk (or standing), from its `movespeed_0` standing, and
    // from its `movespeed_100` at its whole pace again.
    let charge = content.prefabs.get("abilities/NPC/frostfae_chargeupshot");
    let shooter = charge.and_then(|charge| charge.shooter.as_ref()).unwrap();
    let winter_fae = "npc/shadowtitan/pinatagod_minion_pinfae_winter";
    let keys = content.keys.get(winter_fae, &shooter.state);
    let key = |event| keys.and_then(|keys| keys.first(event)).unwrap() + TICK.as_secs_f32();
    let [half, stand, whole] = ["movespeed_50", "movespeed_0", "movespeed_100"].map(key);
    let paced = |v: &[f32; 3], share: f32| {
        let p = v[0].hypot(v[2]);
        [speed, walk].iter().any(|u| (p - share * u).abs() < 1e-2)
    };
    let (mut halved, mut stood, mut went) = (0, 0, 0);
    for &u in &charged {
        let within = |from: f32, to: f32| {
            chilled
                .iter()
                .filter(move |m| (u + from..u + to).contains(&m.0))
        };
        assert!(
            within(half, stand).all(|(_, v)| *v == [0.0; 3] || paced(v, 0.5)),
            "{u}"
        );
        assert!(
            within(stand, whole).all(|(_, v)| v[0] == 0.0 && v[2] == 0.0),
            "{u}"
        );
        halved += within(half, stand).filter(|(_, v)| paced(v, 0.5)).count();
        stood += within(stand, whole).count();
        went += within(whole, whole + 0.5)
            .filter(|(_, v)| paced(v, 1.0))
            .count();
    }
    assert!(
        halved > 0 && stood > 0 && went > 0,
        "{charged:?} {chilled:?}"
    );
    let moves = |from: f32, to: f32| told.iter().filter(move |m| (from..to).contains(&m.0));
    // At `u` a second, or 0.6 of that in a shot (its 0xBA's mod); off the way from `a` to `b`.
    let pace = |v: [f32; 3], u: f32| {
        let p = v[0].hypot(v[2]);
        (p - u).abs() < 1e-2 || (p - 0.6 * u).abs() < 1e-2
    };
    let off_by = |v: [f32; 3], a, b| angle_between(v[0].atan2(v[2]), yaw_to(a, b));
    // From 3 s it runs at Alice beyond 12, then keeps 8 to 12 off her at its walk.
    let runs: Vec<_> = moves(3.02, 10.0)
        .take_while(|m| distance(m.1, m.3) > 12.0)
        .collect();
    let straight = runs
        .iter()
        .all(|m| pace(m.2, speed) && off_by(m.2, m.1, m.3) < 1e-2);
    assert!(runs.len() >= 2 && straight, "{runs:?}");
    // At the circle's edge it runs again for as long as she stands past 12 (FACT: no margin).
    let mut kept = moves(runs.last().unwrap().0 + 0.02, 10.0);
    assert!(kept.all(|m| {
        let away = distance(m.1, m.3);
        let paced = m.2 == [0.0; 3] || pace(m.2, walk) || (away > 12.0 && pace(m.2, speed));
        (8.0..=12.2).contains(&away) && paced
    }));
    // It takes Bob 10 s after its aggro; at its next pick it backs away from him (within its steer
    // angle) at its walk, and stands 8 off him once he stays.
    let aggro = taken(shadow).next().unwrap().0;
    let (by, ..) = *taken(shadow).find(|c| c.2 == bob).unwrap();
    assert!((10.0..12.2).contains(&(by - aggro)), "{by}");
    let backs = |m: &&(f32, [f32; 3], [f32; 3], [f32; 3], [f32; 3])| {
        m.2 != [0.0; 3] && off_by(m.2, m.4, m.1) < 0.2
    };
    let away: Vec<_> = moves(by, 14.0).filter(backs).collect();
    let walks = away.iter().all(|m| pace(m.2, walk));
    assert!(!away.is_empty() && walks, "{away:?}");
    let stop = moves(14.0, 18.0).find(|m| !backs(m)).unwrap();
    assert!((8.0..8.2).contains(&distance(stop.1, stop.4)), "{stop:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step PG6): one hit takes a
/// Vengeful Pinata God drawing nothing from its most to 15 %, and the next tick brings its 18
/// waves, 91 minions past the world's 64 (a Titan's summons count apart), and a `!spawn` still
/// brings mobs. With Alice out of their search, crowding spreads them, told as `MobPushed`: 3 s
/// on, at most two thirds of the pairs within 1 block at 1 s still are. No tick tells her more
/// than 400 events, the births' included. A second one's waves bring only the 9 the Titans' 100
/// leave. Her killing blow on the first gives as much experience as one on a lone Titan, and its
/// 91 are still there 0.5 s on and go 1 s after (the owner's Q4), none of them dying. Her blows
/// are shots into it, which no minion beside it takes, since it stands among them unpushed (step
/// T3).
#[test]
fn a_titans_91_minions_all_come_spread_out_and_leave_after_its_death() {
    use std::{collections::BTreeMap, sync::Arc};
    use trove_content::tables::DamageInfo;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences.iter_mut().for_each(|s| s.weight = 0);
    (seed.plan, seed.tags) = (Some(Arc::new(plan)), vec!["norotate".into()]);
    let mut now = Instant::now();
    let titan = |t: &mut Harness, now| {
        let spawned = t.registry.spawn_mobs(SessionId(1), seed.clone(), 1, now);
        spawned.unwrap().mobs[0].clone()
    };
    let god = titan(&mut t, now);
    // Alice `behind` the Titan `god` standing at `at`, where she stands, and her shot of `share`
    // of its most from there into it alone.
    let put = |t: &mut Harness, god: &MobView, [x, y, z]: [f32; 3], behind: f32| {
        let (sin, cos) = god.yaw.sin_cos();
        let at = Position::new(x - behind * sin, y, z - behind * cos);
        let still = Rotation::default();
        (t.registry.move_player(SessionId(1), at, still, [0.0; 3])).unwrap();
        at.to_array()
    };
    let strike = |t: &mut Harness, god: &MobView, [x, y, z]: [f32; 3], share: f32, now| {
        let mut blow = DamageInfo::DEFAULT;
        (blow.health_share, blow.damage_type) = (share, 0);
        blow.flat = if share == 1.0 { 1_000_000_000 } else { 0 };
        let (sin, cos) = god.yaw.sin_cos();
        let shot = Strike::Shot {
            origin: [x, y + 1.0, z],
            direction: [sin, 0.0, cos],
        };
        let struck = (t.registry).strike(SessionId(1), shot, Some(&blow), now, &|_| true);
        let struck = struck.unwrap();
        let told = to(&struck.events, 1);
        let on_it =
            |e: &WorldEvent| matches!(e, WorldEvent::MobHit { mob, .. } if *mob == god.entity);
        assert!(struck.hits == 1 && told.iter().any(on_it), "{told:?}");
        told
    };
    let owned_by = |told: &[WorldEvent], god: &MobView| -> Vec<EntityId> {
        let born = told.iter().filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => Some(view.entity),
            _ => None,
        });
        born.collect()
    };
    let from = put(&mut t, &god, god.position, 3.0);
    strike(&mut t, &god, from, 0.85, now);
    put(&mut t, &god, god.position, 100.0);
    now += TICK;
    let told = to(&t.registry.tick(now), 1);
    assert!(told.len() <= 400, "{} events at their births", told.len());
    let minions = owned_by(&told, &god);
    assert_eq!(minions.len(), 91);
    assert!(t.registry.spawn_mobs(SessionId(1), fae(), 5, now).is_ok());
    // Where each mob stands, as a player who came now is shown it, and the minions' pairs within
    // 1 block of each other.
    let places = |t: &Harness, now| {
        let mut at = BTreeMap::new();
        for event in to(&t.registry.show_mobs(SessionId(1), now).unwrap(), 1) {
            match event {
                WorldEvent::MobSpawned(view) => at.insert(view.entity, view.position),
                WorldEvent::MobMoved { mob, position, .. } => at.insert(mob, position),
                _ => None,
            };
        }
        at
    };
    let close = |at: &BTreeMap<EntityId, [f32; 3]>| -> usize {
        let pairs = minions.iter().enumerate().map(|(n, a)| {
            let near = minions[n + 1..]
                .iter()
                .filter(|b| distance(at[a], at[b]) < 1.0);
            near.count()
        });
        pairs.sum()
    };
    let (start, mut landed, mut pushed) = (now, None, 0);
    while now - start < Duration::from_secs(3) {
        now += TICK;
        let told = to(&t.registry.tick(now), 1);
        assert!(told.len() <= 400, "more than 400 events");
        let pushes = told.iter().filter(
            |event| matches!(event, WorldEvent::MobPushed { mob, .. } if minions.contains(mob)),
        );
        pushed += pushes.count();
        if now - start >= Duration::from_secs(1) {
            landed = landed.or(Some(close(&places(&t, now))));
        }
    }
    let (left, landed) = (close(&places(&t, now)), landed.unwrap());
    assert!(3 * left <= 2 * landed, "{left} of {landed}");
    assert!(pushed > 0);
    // A second one, hit to 15 % 100 blocks ahead of the first, brings the 9 left of the Titans'
    // 100.
    put(&mut t, &god, god.position, -100.0);
    let other = titan(&mut t, now);
    let from = put(&mut t, &other, other.position, 3.0);
    strike(&mut t, &other, from, 0.85, now);
    now += TICK;
    assert_eq!(owned_by(&to(&t.registry.tick(now), 1), &other).len(), 9);
    let at = places(&t, now)[&god.entity];
    let from = put(&mut t, &god, at, 3.0);
    let killed = strike(&mut t, &god, from, 1.0, now);
    let (death, mut told, mut gone) = (now, Vec::new(), Vec::new());
    while now - death < Duration::from_millis(1_200) {
        now += TICK;
        let ticked = to(&t.registry.tick(now), 1);
        let leave = ticked.iter().filter(
            |event| matches!(event, WorldEvent::MobRemoved { mob, .. } if minions.contains(mob)),
        );
        gone.extend(leave.map(|_| now - death));
        told.extend(ticked);
    }
    let after = |gone: &Duration| *gone == Duration::from_secs(1);
    assert!(gone.len() == 91 && gone.iter().all(after), "{gone:?}");
    let died = |event: &WorldEvent| match event {
        WorldEvent::MobHit { mob, died, .. } => *died && minions.contains(mob),
        WorldEvent::MobState { mob, state } => *state == MobState::Dead && minions.contains(mob),
        _ => false,
    };
    assert!(!killed.iter().chain(&told).any(died));
    // That blow gives as much experience as one on a lone Titan.
    let lone = titan(&mut t, now);
    let from = put(&mut t, &lone, lone.position, 3.0);
    let gained = [killed, strike(&mut t, &lone, from, 1.0, now)].map(|told| {
        let gained = told.iter().map(|event| match event {
            WorldEvent::ExperienceGained { amount, .. } => *amount,
            _ => 0,
        });
        gained.sum::<u32>()
    });
    assert!(gained[0] > 0 && gained[0] == gained[1], "{gained:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step B5): the 91 minions of a
/// Vengeful Pinata God's waves, which one hit to 15 % brings, are born facing a world yaw of 0, 90
/// or 180°, each at least 20 times, never 270° (OBSERVED 103-463 capture 2026-11-14: 25, 40 and 26
/// of 91).
#[test]
fn a_titans_summons_are_born_facing_0_90_or_180_degrees() {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    use std::sync::Arc;
    use trove_content::tables::DamageInfo;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    (t.registry.join_hub(&mut t.store, SessionId(1), alice)).unwrap();
    let (_, mut seed) = (content.titan_seed(3, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    plan.sequences.iter_mut().for_each(|s| s.weight = 0);
    seed.plan = Some(Arc::new(plan));
    let mut now = Instant::now();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap();
    let god = spawned.mobs[0].clone();
    let ([x, y, z], (sin, cos)) = (god.position, god.yaw.sin_cos());
    let behind = Position::new(x - 3.0 * sin, y, z - 3.0 * cos);
    (t.registry
        .move_player(SessionId(1), behind, Rotation::default(), [0.0; 3]))
    .unwrap();
    let mut blow = DamageInfo::DEFAULT;
    (blow.health_share, blow.damage_type) = (0.85, 0);
    let only = |entity| entity == god.entity;
    let struck = (t.registry).strike(SessionId(1), Strike::Ability, Some(&blow), now, &only);
    assert_eq!(struck.unwrap().hits, 1);
    now += TICK;
    let born = to(&t.registry.tick(now), 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if view.owner == Some(god.entity) => Some(view.yaw),
            _ => None,
        });
    let yaws: Vec<f32> = born.collect();
    // How many face each quarter turn, 0° first.
    let off = |yaw: f32, turn: f32| {
        (yaw - turn)
            .rem_euclid(TAU)
            .min((turn - yaw).rem_euclid(TAU))
    };
    let turns = [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2];
    let turns = turns.map(|turn| yaws.iter().filter(|&&yaw| off(yaw, turn) < 1e-4).count());
    assert_eq!(yaws.len(), 91);
    assert!(
        turns.iter().sum::<usize>() == 91 && turns[..3].iter().all(|&n| n >= 20) && turns[3] == 0,
        "{turns:?}"
    );
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans step HK1): a Hydrakken born as
/// `!titan 4` bears it, Alice facing 0.6 rad, stands alone 15 blocks along her facing, facing
/// her. While she walks from 10 to 54 blocks off and once round behind it for 60 s it fights her
/// and tells no move or turn, and for 30 s after she leaves it neither steps nor turns; a Spike
/// Walker born beside her walks at her. Bob, still loading, watches. She takes no damage.
#[test]
fn a_titan_that_never_walks_stands_ahead_of_its_admin_and_neither_moves_nor_turns() {
    use std::{f32::consts::TAU, sync::Arc};
    use trove_world::mobs::{angle_between, yaw_to};
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let mut alice = PlayerSeed::new(t.account("Alice"));
    alice.base_stats[trove_world::combat::INCOMING_DAMAGE] = -100.0; // whatever snakes add (HK5)
    let mut bob = PlayerSeed::new(t.account("Bob"));
    bob.loading = true;
    for (session, seed) in [(1, alice), (2, bob)] {
        let joined = t.registry.join_hub(&mut t.store, SessionId(session), seed);
        joined.unwrap();
    }
    let (facing, admin) = (Rotation::new(0.6, 0.0), Position::new(1.5, 32.0, -0.5));
    let go = |t: &mut Harness, at, way| {
        let moved = t.registry.move_player(SessionId(1), at, facing, way);
        moved.unwrap();
    };
    go(&mut t, admin, [0.0; 3]);
    let start = Instant::now();
    let titan = |t: &mut Harness, floor| {
        let (_, seed) =
            (content.titan_seed(floor, trove_world::tower::Difficulty::Normal)).unwrap();
        let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, start);
        spawned.unwrap().mobs.remove(0)
    };
    let (hydra, walker) = (titan(&mut t, 4), titan(&mut t, 1));
    let (sin, cos) = facing.yaw.sin_cos();
    let ahead = [admin.x + 15.0 * sin, 0.0, admin.z + 15.0 * cos];
    let faces = angle_between(hydra.yaw, yaw_to(hydra.position, admin.to_array()));
    let off = distance(hydra.position, ahead);
    assert!(off < 0.71 && faces < 1e-3, "{hydra:?}");
    let [x, y, z] = hydra.position;
    let (mut now, mut stirs, mut attacked, mut walked) = (start, Vec::new(), false, false);
    while now - start < Duration::from_secs(90) {
        now += TICK;
        let at = (now - start).as_secs_f32();
        if at <= 60.0 {
            let (away, bearing) = (10.0 + 44.0 * at / 60.0, hydra.yaw + TAU * at / 60.0);
            let (sin, cos) = bearing.sin_cos();
            let (out, round) = (44.0 / 60.0, away * TAU / 60.0);
            let way = [out * sin + round * cos, 0.0, out * cos - round * sin];
            let her = Position::new(x + away * sin, y, z + away * cos);
            go(&mut t, her, way);
        } else if t.registry.world_of(SessionId(1)).is_some() {
            t.registry.leave(&mut t.store, SessionId(1)).unwrap();
        }
        for event in to(&t.registry.tick(now), 2) {
            match event {
                WorldEvent::MobMoved { mob, velocity, .. } if mob == walker.entity => {
                    walked |= velocity != [0.0; 3];
                }
                WorldEvent::MobAttack { mob, .. } if mob == hydra.entity => attacked = true,
                WorldEvent::MobMoved { mob, .. }
                | WorldEvent::MobPosition { mob, .. }
                | WorldEvent::MobVelocity { mob, .. }
                | WorldEvent::MobPushed { mob, .. }
                | WorldEvent::MobTurned { mob, .. }
                    if mob == hydra.entity =>
                {
                    stirs.push((at, event));
                }
                _ => {}
            }
        }
    }
    assert!(attacked && walked, "{attacked} {walked}");
    // Its target gone, it is told standing where it was born, as it faced, and nothing more.
    let stands = |event: &WorldEvent| {
        matches!(*event, WorldEvent::MobMoved { position, yaw, velocity, .. }
            if position == hydra.position && yaw == hydra.yaw && velocity == [0.0; 3])
    };
    let fought = stirs.iter().any(|(at, _)| *at <= 60.0);
    assert!(!fought && stirs.iter().all(|(_, e)| stands(e)), "{stirs:?}");
}

/// Install-gated (`TROVE_INSTALL`), events only (Shadow Titans B3): the Daughter drawing only her
/// launcher, cooling 1 s here, whose keys are `movespeed_30` at 0 s, `rotate_off` 0.267,
/// `movespeed_0` 0.3, `rotate_on` 1.533 and `movespeed_100` 1.567 (FACT). Its key at 0 s tells
/// nothing; `movespeed_0` adds her `movespeed` slow, × 0 from her, and `movespeed_100` removes it;
/// her AI flags go 1 at `rotate_off` and 0 at `rotate_on`. Its first use touches its slot's item,
/// its cooldown's end is told, and her next use touches nothing.
#[test]
fn a_titans_keys_tell_its_slow_and_its_turn_but_a_drawn_uses_keys_at_0_s_tell_nothing() {
    use std::sync::Arc;
    use trove_world::mobs::sheet::MobModifier;
    let Some(root) = std::env::var_os("TROVE_INSTALL") else {
        eprintln!("TROVE_INSTALL is not set: skipped");
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let content = Arc::new(trove_world::WorldContent::from_install(&install, "en").unwrap());
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    let (_, mut seed) = (content.titan_seed(6, trove_world::tower::Difficulty::Normal)).unwrap();
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for sequence in &mut plan.sequences {
        let alone = u32::from(sequence.moves[0].slot == 0);
        (sequence.weight, sequence.condition, sequence.gate) = (alone, None, None);
        sequence.moves[0].cooldown = Duration::from_secs(1);
    }
    seed.plan = Some(Arc::new(plan));
    let launcher =
        trove_content::tables::prefab_key(seed.prefab.as_ref().unwrap().brain_abilities()[0]);
    let mut now = Instant::now();
    let her = (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone();
    let ([x, y, z], (sin, cos)) = (her.position, her.yaw.sin_cos());
    let ahead = Position::new(x + 6.0 * sin, y, z + 6.0 * cos);
    let still = Rotation::default();
    (t.registry.move_player(SessionId(1), ahead, still, [0.0; 3])).unwrap();
    // What Alice is told of her, at seconds from her first use, to 2.5 s after it.
    let (start, mut used, mut seen) = (now, None::<Instant>, Vec::new());
    while used.is_none_or(|from| now - from < Duration::from_millis(2_500)) {
        assert!(now - start < Duration::from_secs(10), "no launcher");
        now += TICK;
        let events = to(&t.registry.tick(now), 1);
        let uses =
            |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == her.entity);
        used = used.or(events.iter().any(uses).then_some(now));
        let at = used.map_or(-1.0, |from| (now - from).as_secs_f32());
        seen.extend(events.into_iter().map(|event| (at, event)));
    }
    let tick = TICK.as_secs_f32();
    let late = |at: f32, due: f32| (-1e-3..=tick + 1e-3).contains(&(at - due));
    let (mut told, mut slows) = (Vec::new(), Vec::new());
    for (at, event) in seen.iter().filter(|(at, _)| *at >= 0.0) {
        match event {
            WorldEvent::MobAttack { mob, touch, .. } if *mob == her.entity => {
                told.push((*at, format!("used {touch:?}")));
            }
            WorldEvent::MobAiFlags { mob, flags } if *mob == her.entity => {
                told.push((*at, format!("flags {flags}")));
            }
            WorldEvent::MobCooled {
                mob,
                path,
                effect: false,
                ..
            } if *mob == her.entity => {
                told.push((*at, format!("cooled {}", *path == launcher)));
            }
            WorldEvent::MobSheetChanged { mob, change } if *mob == her.entity => {
                let slow = |entry: &MobModifier| entry.modifier.label == "movespeed";
                for (key, entry) in change.added.iter().filter(|(_, entry)| slow(entry)) {
                    let (m, source) = (&entry.modifier, entry.source);
                    let mine = source == her.entity.0 as i64;
                    told.push((*at, format!("slow {} {} {} {mine}", m.stat, m.op, m.amount)));
                    slows.push(*key);
                }
                let removed = change.removed.iter().filter(|key| slows.contains(key));
                told.extend(removed.map(|_| (*at, "removed".to_owned())));
            }
            _ => {}
        }
    }
    let touch = trove_world::SlotTouch {
        item: her.ability,
        component: 0x6C,
        group: 19,
    };
    let due = [
        (0.0, format!("used {:?}", Some(touch))),
        (0.267, "flags 1".to_owned()),
        (0.3, "slow 8 4 0 true".to_owned()),
        (1.0, "cooled true".to_owned()),
        (1.533, "flags 0".to_owned()),
        (1.567, "removed".to_owned()),
    ];
    let first: Vec<&(f32, String)> = told.iter().filter(|(at, _)| *at < 1.9).collect();
    assert_eq!(first.len(), due.len(), "{told:?}");
    for ((at, what), (when, expected)) in first.iter().zip(&due) {
        assert!(late(*at, *when) && what == expected, "{told:?}");
    }
    assert!(
        told.iter()
            .any(|(at, what)| *at >= 1.9 && what == "used None"),
        "{told:?}"
    );
}

// ----- the glitches step ML1: roster mobs swing by their files -----

/// The roster's fae as a made-up `meleeBasic` {f1 2, f3 1.3, f6 14, stat 24 at 1}, `norotate`, of
/// the one sequence `ability`, an `AreaPhysics` use behind `gate`, whose swing plays 1.0 s at its
/// feet, its hit window 0.30 to 0.47 s: the fixture content with it and its kind.
fn ml1_content(
    ability: trove_content::tables::Prefab,
    gate: Option<trove_content::tables::MeleeShape>,
) -> std::sync::Arc<trove_world::WorldContent> {
    ml1_content_as(ability, gate, |fae| fae)
}

/// [`ml1_content`] with its fae as `made` makes it.
fn ml1_content_as(
    ability: trove_content::tables::Prefab,
    gate: Option<trove_content::tables::MeleeShape>,
    made: impl FnOnce(trove_content::tables::Prefab) -> trove_content::tables::Prefab,
) -> std::sync::Arc<trove_world::WorldContent> {
    use trove_content::tables::{
        Behaviour, BlockAttacks, BrainShape, CreatureKeys, CreatureShots, Prefab, Prefabs,
        Sequence, SwingPath, SwingSample, prefab_key,
    };
    const FAE: &str = "npc/fae_shadow_mwarrior";
    let mut stats = vec![0.0; 47];
    (stats[11], stats[12], stats[24]) = (1.0, 1.0, 1.0);
    let creature = Prefab {
        path: FAE.into(),
        kind: trove_world::mobs::CREATURE_KIND,
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            ..Behaviour::DEFAULT
        }),
        sequences: vec![Sequence {
            abilities: vec![ability.path.clone()],
            weight: 1,
            condition: None,
        }],
        action_time: Some(1.3),
        search: Some(14.0),
        tags: vec!["norotate".into()],
        stats: Some(stats),
        ..Prefab::default()
    };
    let creature = made(creature);
    let ability = Prefab {
        brain_use: Some("AreaPhysics".into()),
        brain_shape: gate.map(|shape| BrainShape {
            shape,
            bone: None,
            offset: [0.0; 3],
        }),
        ..ability
    };
    let pose = |time| SwingSample {
        time,
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let path = SwingPath {
        ability: prefab_key(&ability.path),
        state: "melee".into(),
        variant: "melee".into(),
        animation: String::new(),
        bone: String::new(),
        duration: 1.0,
        at_attack_speed: false,
        events: vec![(0.30, "hit_begin".into()), (0.47, "hit_end".into())],
        samples: vec![pose(0.0), pose(1.0)],
    };
    let swings = [((FAE.to_owned(), prefab_key(&ability.path)), path)];
    let prefabs = Prefabs::from_prefabs([creature.clone(), ability]);
    let mut content = (*crate::common::content())
        .clone()
        .with_prefabs(prefabs.clone());
    content.swings = swings.into_iter().collect();
    let (id, mob) = (content.data.roster())
        .find(|(_, mob)| mob.prefab == FAE)
        .unwrap();
    let (attacks, keys, shots) = (
        BlockAttacks::default(),
        CreatureKeys::default(),
        CreatureShots::default(),
    );
    let tables = (&attacks, &content.swings, &keys, &shots);
    let kind = trove_world::MobKind::of(mob, &creature, &prefabs, tables, &content.data);
    content.mob_kinds.insert(id, kind);
    std::sync::Arc::new(content)
}

/// A made-up 0x6C at `path` of no bone, in `shape`, its hit of `block_damage` (f31) at power 1000.
fn ml1_melee(
    path: &str,
    shape: trove_content::tables::MeleeShape,
    block_damage: i64,
) -> trove_content::tables::Prefab {
    use trove_content::tables::{BrainSwing, DamageParameters, MeleeVolume, Prefab};
    let hit = trove_content::tables::DamageInfo {
        damage_type: 0,
        factor: 1.0,
        power: Some(1_000),
        block_damage,
        ..trove_content::tables::DamageInfo::DEFAULT
    };
    let hit = DamageParameters {
        hit,
        on_hit: String::new(),
        second_effect: String::new(),
    };
    Prefab {
        path: path.into(),
        hits: vec![(0x6C, 0, hit)],
        melee: Some(MeleeVolume { shape, bone: None }),
        swing: Some(BrainSwing {
            state: "melee".into(),
            ..BrainSwing::default()
        }),
        ..Prefab::default()
    }
}

/// What a fight of the fae of `content` told for 5 s in an adventure world, in ms from its birth:
/// its uses, its hits on Alice, whether it chased her, the blocks it wore by how much, and where a
/// red block was laid first beside it where `block`. Alice, of 1e9 health, stands where `place`
/// puts her each tick from the fae's feet and facing and when it first used.
struct Ml1Run {
    laid: Option<trove_world::BlockPos>,
    uses: Vec<u64>,
    hits: Vec<u64>,
    chased: bool,
    worn: Vec<(trove_world::BlockPos, u32)>,
}

fn ml1_fight(
    content: std::sync::Arc<trove_world::WorldContent>,
    block: bool,
    place: impl Fn([f32; 3], [f32; 2], Option<u64>) -> [f32; 3],
) -> Ml1Run {
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = trove_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, std::sync::Arc::clone(&content), Box::new(factory));
    let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let alice = crate::common::joined_entity(&joined.unwrap(), 1);
    let feet = (crate::common::SURFACE + 1) as f32;
    let stand = |t: &mut Harness, [x, y, z]: [f32; 3]| {
        let moved = (t.registry).move_player(
            SessionId(1),
            Position::new(x, y, z),
            Rotation::default(),
            [0.0; 3],
        );
        moved.unwrap();
    };
    stand(&mut t, [0.5, feet, 0.5]);
    let kind = content.data.by_prefab("npc/fae_shadow_mwarrior").unwrap();
    let seed = content.mob_seed(kind, 1, trove_world::mobs::MobRank::Normal);
    let start = Instant::now();
    let fae = (t.registry.spawn_mobs(SessionId(1), seed, 1, start).unwrap()).mobs[0].clone();
    let ahead = [fae.yaw.sin(), fae.yaw.cos()];
    // A cell 2 ahead and 1 to its side, which a wedge's slam reaches.
    let [x, y, z] = fae.position;
    #[allow(clippy::cast_possible_truncation)]
    let cell = |v: f32| v.floor() as i32;
    let [sx, sz] = ahead;
    let beside =
        trove_world::BlockPos::new(cell(x + 2.0 * sx + sz), cell(y), cell(z + 2.0 * sz - sx));
    let laid = block.then_some(beside);
    if let Some(pos) = laid {
        let laid = t.registry.edit_block(SessionId(1), pos, crate::common::RED);
        laid.unwrap();
    }
    let mut run = Ml1Run {
        laid,
        uses: Vec::new(),
        hits: Vec::new(),
        chased: false,
        worn: Vec::new(),
    };
    for tick in 1..=125 {
        let ms = 40 * tick;
        stand(
            &mut t,
            place(fae.position, ahead, run.uses.first().copied()),
        );
        for event in to(
            &t.registry.tick(start + TICK * u32::try_from(tick).unwrap()),
            1,
        ) {
            match event {
                WorldEvent::MobAttack { mob, .. } if mob == fae.entity => run.uses.push(ms),
                WorldEvent::PlayerHurt {
                    victim, attacker, ..
                } if (victim, attacker) == (alice, fae.entity) => {
                    run.hits.push(ms);
                }
                WorldEvent::MobState {
                    mob,
                    state: MobState::Chase { .. },
                } if mob == fae.entity => {
                    run.chased = true;
                }
                WorldEvent::BlockDamaged {
                    pos,
                    amount,
                    hitter,
                    ..
                } if hitter == fae.entity => run.worn.push((pos, amount)),
                _ => {}
            }
        }
    }
    run
}

/// The glitches step ML1, events only: a roster `meleeBasic` swings its 0x6C on the engine, by its
/// files. Its fae of a `basic_attack_melee`-like capsule r 1.0 × 0.5, gated by one r 1.0 × 1.5,
/// both at its feet: Alice level 1.2 ahead is hit inside its window and swung at again 1.30 to
/// 1.40 s on; held 2.5 up 1.0 ahead she is never hit; stepping 1.5 behind it a tick into its
/// swing, it turning never (`norotate`, as a use's `rotate_off` holds it), its swing misses her;
/// 20 off she is never chased (its idle take is its f6 of 14; f6 + 10 serves only between
/// sequences); and a wedge slam of f31 10 wears a block beside it by 10. Today's cylinder hit her
/// 2.5 up and behind, and wore nothing.
#[test]
fn a_roster_mobs_swing_hits_by_its_shape_and_window_and_its_period_runs_from_its_draw() {
    use trove_content::tables::MeleeShape;
    let melee = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 0.5,
    };
    let gate = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 1.5,
    };
    let content = ml1_content(ml1_melee("abilities/test/ml1_melee", melee, 0), Some(gate));
    let at = |[x, y, z]: [f32; 3], [sx, sz]: [f32; 2], out: f32, up: f32| {
        [x + sx * out, y + up, z + sz * out]
    };
    let level = ml1_fight(content.clone(), false, |fae, ahead, _| {
        at(fae, ahead, 1.2, 0.0)
    });
    let (first, hits) = (level.uses[0], &level.hits);
    let inside = hits
        .iter()
        .any(|hit| (first + 300..=first + 480).contains(hit));
    let gap = level.uses[1] - first;
    assert!(
        inside && (1_300..=1_400).contains(&gap),
        "{:?} {hits:?}",
        level.uses
    );
    let high = ml1_fight(content.clone(), false, |fae, ahead, _| {
        at(fae, ahead, 1.0, 2.5)
    });
    assert!(high.chased && high.hits.is_empty(), "{:?}", high.hits);
    let behind = ml1_fight(content.clone(), false, |fae, ahead, used| match used {
        Some(_) => at(fae, ahead, -1.5, 0.0),
        None => at(fae, ahead, 1.2, 0.0),
    });
    assert!(
        !behind.uses.is_empty() && behind.hits.is_empty(),
        "{:?}",
        behind.hits
    );
    let far = ml1_fight(content, false, |fae, ahead, _| at(fae, ahead, 20.0, 0.0));
    assert!(!far.chased && far.uses.is_empty());
    let wedge = MeleeShape::Wedge {
        near: 0.5,
        far: 4.0,
        length: 5.5,
        height: 2.5,
    };
    let slam = ml1_content(ml1_melee("abilities/test/ml1_slam", wedge, 10), None);
    let slammed = ml1_fight(slam, true, |fae, ahead, _| at(fae, ahead, 1.2, 0.0));
    let laid = slammed.laid.unwrap();
    assert!(slammed.worn.contains(&(laid, 10)), "{:?}", slammed.worn);
}

// ----- the glitches step ML4: who a brain may take -----

/// A fight of a fae of `content` born beside Alice at her height `up`: its cell, the blocks Alice
/// lays and clears round it, and its ticks.
struct Ml4 {
    t: Harness,
    fae: EntityId,
    cell: [i32; 3],
    start: Instant,
    tick: u32,
}

impl Ml4 {
    fn new(content: std::sync::Arc<trove_world::WorldContent>, up: i32) -> Self {
        let kind = content.data.by_prefab("npc/fae_shadow_mwarrior").unwrap();
        let seed = content.mob_seed(kind, 1, trove_world::mobs::MobRank::Normal);
        Self::born(content, up, seed)
    }

    /// A fight of a mob of `kind` of `content`, as [`Ml4::new`].
    fn born(content: std::sync::Arc<trove_world::WorldContent>, up: i32, kind: MobSeed) -> Self {
        let factory = crate::common::flat_worlds(&content.blocks);
        let store = trove_store::Store::open_in_memory().unwrap();
        let mut t = Harness::with_factory(store, content.clone(), Box::new(factory));
        let zone = trove_world::worlds::ZoneLevel::new(1).unwrap();
        let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
        let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
        let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
        joined.unwrap();
        let (cell, start) = ([0, crate::common::SURFACE + 1, 0], Instant::now());
        let (fae, tick) = (EntityId(0), 0);
        let mut run = Self {
            t,
            fae,
            cell,
            start,
            tick,
        };
        run.alice_at(0, up);
        let born = run.t.registry.spawn_mobs(SessionId(1), kind, 1, start);
        let born = &born.unwrap().mobs[0];
        #[allow(clippy::cast_possible_truncation)]
        let [x, _, z] = born.position.map(|v| v.floor() as i32);
        (run.fae, run.cell[0], run.cell[2]) = (born.entity, x, z);
        run
    }

    /// Alice stands `dx` along +x of the fae's cell's centre, `up` over the ground.
    fn alice_at(&mut self, dx: i32, up: i32) {
        let [x, y, z] = self.cell;
        let at = Position::new((x + dx) as f32 + 0.5, (y + up) as f32, z as f32 + 0.5);
        let moved = (self.t.registry).move_player(SessionId(1), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    }

    /// `block` at each of `cells`, offsets from the fae's cell.
    fn lay(&mut self, cells: &[[i32; 3]], block: trove_world::Block) {
        for [dx, dy, dz] in cells {
            let [x, y, z] = self.cell;
            let pos = trove_world::BlockPos::new(x + dx, y + dy, z + dz);
            let laid = self.t.registry.edit_block(SessionId(1), pos, block);
            laid.unwrap();
        }
    }

    /// The ticks of the next `ms`: the ms from its birth of its first chase among them.
    fn chases_within(&mut self, ms: u32) -> Option<u32> {
        let told = self.told_within(ms).into_iter();
        told.filter(|(_, what)| *what == "chase")
            .map(|(at, _)| at)
            .next()
    }

    /// The ticks of the next `ms`: its chases, give-ups, swings, shots and hits on Alice she was
    /// told, at the ms from its birth.
    fn told_within(&mut self, ms: u32) -> Vec<(u32, &'static str)> {
        let mut told = Vec::new();
        for _ in 0..ms / 40 {
            self.tick += 1;
            for event in to(&self.t.registry.tick(self.start + TICK * self.tick), 1) {
                let (of, what) = match event {
                    WorldEvent::MobState { mob, state } => match state {
                        MobState::Chase { .. } => (mob, "chase"),
                        MobState::GiveUp => (mob, "give up"),
                        _ => continue,
                    },
                    WorldEvent::MobAttack { mob, .. } => (mob, "swing"),
                    WorldEvent::BulletFired { owner, .. } => (owner, "shot"),
                    WorldEvent::PlayerHurt { attacker, .. } => (attacker, "hit"),
                    _ => continue,
                };
                if of == self.fae {
                    told.push((40 * self.tick, what));
                }
            }
        }
        told
    }
}

// ----- the glitches step ML5: the use gate -----

/// The glitches step ML5, events only: a firefly whose shot's `Shoot` gate (FACT `FUN_140700920`)
/// finds Alice in no line from it, sealed in a hut 4 off, neither swings nor shoots, and gives up
/// its 10 s after its aggro, as a refused shot leaves its give-up running; the hut gone, it shoots
/// every 2 s. Today's shot into the hut every 2 s and never gave up. A pen keeps its tactics,
/// which ignore its walking, and a later path follow from finding a line.
#[test]
fn a_firefly_holds_fire_while_no_line_finds_its_target_and_gives_up_on_time() {
    use trove_content::tables::{Prefab, Prefabs};
    let shoot = Prefab {
        path: "abilities/npc/firefly_shoot".into(),
        brain_use: Some("Shoot".into()),
        shooter: Some(trove_world::mobs::firefly_shooter()),
        ..Prefab::default()
    };
    let prefabs = Prefabs::from_prefabs([trove_world::mobs::firefly_bullet(), shoot]);
    let content = std::sync::Arc::new((*crate::common::content()).clone().with_prefabs(prefabs));
    let ranged = trove_world::MobAttack::Ranged(firefly_attack());
    let mut run = Ml4::born(content, 0, mob("firefly", HEALTH).with_attack(ranged));
    run.alice_at(4, 0);
    run.lay(&hut(), crate::common::STONE);
    let told = run.told_within(12_000);
    let at = |what| -> Vec<u32> {
        let at = told.iter().filter(|(_, told)| *told == what);
        at.map(|(at, _)| *at).collect()
    };
    assert!(at("swing").is_empty() && at("shot").is_empty(), "{told:?}");
    let given = at("give up")[0] - at("chase")[0];
    assert!((10_000..=10_400).contains(&given), "{given}");
    run.lay(&hut(), trove_world::Block::Air);
    let told = run.told_within(8_000);
    let shots: Vec<u32> = told
        .iter()
        .filter(|(_, what)| *what == "shot")
        .map(|(at, _)| *at)
        .collect();
    assert!(shots.len() >= 2, "{told:?}");
    assert!(
        shots.windows(2).all(|pair| pair[1] - pair[0] == 2_000),
        "{shots:?}"
    );
}

/// A sealed hut round the cell 4 along +x of the fae's: walls 2 high, its doorway on the fae's
/// side first, and a roof.
fn hut() -> Vec<[i32; 3]> {
    let walls = [[3, 0], [5, 0], [4, -1], [4, 1]].into_iter();
    let mut hut: Vec<_> = walls.flat_map(|[x, z]| [[x, 0, z], [x, 1, z]]).collect();
    hut.push([4, 2, 0]);
    hut
}

/// The glitches step ML4, events only: who a brain may take (FACT `FUN_140779bb0`). The roster's
/// fae of 0x56 f22 and f6 14 never takes Alice sealed in a hut 4 away, in 5 s of picks, and takes
/// her within 0.3 s of its doorway's cut; one of f23 alone (no walk) takes her only once the hut
/// is gone; one of no gravity born 3 up takes her on open ground 8 off; and a Titan of f6 35
/// takes her 30 off with a pillar on the line between. Today's took her through every wall.
#[test]
fn a_brain_takes_only_a_target_it_can_walk_to_or_with_f23_see() {
    use trove_content::tables::{MeleeShape, Prefab};
    let melee = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 0.5,
    };
    // Of f22 where `walks_to`, else of f23 alone.
    let fae = |walks_to: bool, made: fn(Prefab) -> Prefab| {
        let ability = ml1_melee("abilities/test/ml4_melee", melee, 0);
        let sees_to = !walks_to;
        ml1_content_as(ability, None, move |p| {
            made(Prefab {
                walks_to,
                sees_to,
                ..p
            })
        })
    };
    let (air, stone, hut) = (trove_world::Block::Air, crate::common::STONE, hut());
    let mut walker = Ml4::new(fae(true, |p| p), 0);
    walker.alice_at(4, 0);
    walker.lay(&hut, stone);
    assert_eq!(walker.chases_within(5_000), None, "sealed in");
    walker.lay(&hut[..2], air);
    let chase = walker.chases_within(1_000).expect("through the doorway");
    assert!(chase <= 5_000 + 300, "{chase}");

    let mut seer = Ml4::new(fae(false, |p| p), 0);
    seer.alice_at(4, 0);
    seer.lay(&hut, stone);
    assert_eq!(seer.chases_within(2_000), None, "unseen");
    seer.lay(&hut, air);
    let chase = seer.chases_within(1_000).expect("seen");
    assert!(chase <= 2_000 + 300, "{chase}");

    let hovers = |p| Prefab {
        gravity: Some(0.0),
        ..p
    };
    let mut flyer = Ml4::new(fae(true, hovers), 3);
    flyer.alice_at(8, 0);
    assert!(flyer.chases_within(1_000).is_some(), "3 up");

    let titan = |p: Prefab| Prefab {
        search: Some(35.0),
        behaviour: Some(trove_content::tables::Behaviour {
            class: "meleeBoss".into(),
            ..trove_content::tables::Behaviour::DEFAULT
        }),
        ..p
    };
    let mut titan = Ml4::new(fae(true, titan), 0);
    let pillar: Vec<[i32; 3]> = (0..6).map(|dy| [15, dy, 0]).collect();
    titan.lay(&pillar, stone);
    titan.alice_at(30, 0);
    assert!(titan.chases_within(1_000).is_some(), "round the pillar");
}

// ----- the glitches step ML6: the chase -----

/// The glitches step ML6, events only: a chase walks its path (FACT `FUN_1406130a0`,
/// `FUN_140704b20`). The roster's fae, turning, outside a house whose one door faces aside, walks
/// round to it and in and hits Alice inside; three plain fae that come in through a door with
/// Alice just inside it stand apart round her, at their places; under Alice on a pillar 2 high 3
/// off, which its walk's climb of 1 cannot reach, it stands and faces her, every heading it is
/// told the same. Today's pressed on the house's wall and walked into the pillar.
#[test]
fn a_chaser_walks_its_path_in_through_a_door_and_stands_under_a_pillar_it_cannot_climb() {
    use trove_content::tables::{MeleeShape, Prefab};
    let melee = MeleeShape::Lengthwise {
        radius: 1.0,
        length: 0.5,
    };
    let ability = ml1_melee("abilities/test/ml6_melee", melee, 0);
    let turning = |p| Prefab {
        tags: Vec::new(),
        ..p
    };
    let content = ml1_content_as(ability, None, turning);
    let mut house = Ml4::new(content.clone(), 0);
    house.alice_at(5, 0);
    let walls = (3..=7).flat_map(|x| (-2..=2i32).map(move |z| [x, z]));
    let walls = walls.filter(|&[x, z]| (x % 4 == 3 || z.abs() == 2) && [x, z] != [5, 2]);
    let walls: Vec<_> = walls.flat_map(|[x, z]| [[x, 0, z], [x, 1, z]]).collect();
    house.lay(&walls, crate::common::STONE);
    let told = house.told_within(8_000);
    assert!(told.iter().any(|(_, what)| *what == "hit"), "{told:?}");

    // Three plain fae come in through a wider house's door, Alice just inside it: each stands at
    // its own place round her, none in her cell at its path's end.
    let mut three = Ml4::born(crate::common::content(), 0, fae());
    let more = (three.t.registry).spawn_mobs(SessionId(1), fae(), 2, three.start);
    assert_eq!(more.unwrap().mobs.len(), 2);
    three.alice_at(6, 0);
    let walls = (3..=9).flat_map(|x| (-4..=1i32).map(move |z| [x, z]));
    let walls = walls.filter(|&[x, z]| (x % 6 == 3 || z == -4 || z == 1) && [x, z] != [6, 1]);
    let walls: Vec<_> = walls.flat_map(|[x, z]| [[x, 0, z], [x, 1, z]]).collect();
    three.lay(&walls, crate::common::STONE);
    three.told_within(6_000);
    let now = three.start + TICK * three.tick;
    let shown = to(&three.t.registry.show_mobs(SessionId(1), now).unwrap(), 1);
    let places: Vec<[f32; 3]> = (shown.iter())
        .filter_map(|event| match event {
            WorldEvent::MobMoved { position, .. } => Some(*position),
            _ => None,
        })
        .collect();
    assert_eq!(places.len(), 3);
    for (i, a) in places.iter().enumerate() {
        for b in &places[i + 1..] {
            assert!(distance(*a, *b) >= 1.0, "{places:?} apart");
        }
    }

    let mut pillar = Ml4::new(content, 0);
    pillar.lay(&[[3, 0, 0], [3, 1, 0]], crate::common::STONE);
    pillar.alice_at(3, 2);
    let mut headings = Vec::new();
    for _ in 0..75 {
        pillar.tick += 1;
        let now = pillar.start + TICK * pillar.tick;
        for event in to(&pillar.t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobMoved {
                    mob, yaw, velocity, ..
                } if mob == pillar.fae => {
                    headings.push((pillar.tick, yaw, velocity));
                }
                WorldEvent::MobTurned { mob, yaw } if mob == pillar.fae => {
                    headings.push((pillar.tick, yaw, [0.0; 3]));
                }
                _ => {}
            }
        }
    }
    // Alice stands along +x of it.
    let faces = |yaw: f32| (yaw - std::f32::consts::FRAC_PI_2).abs() < 0.3;
    assert!(!headings.is_empty(), "never faced her");
    assert!(
        (headings.iter()).all(|&(_, yaw, velocity)| faces(yaw) && velocity == [0.0; 3]),
        "{headings:?}"
    );
}
