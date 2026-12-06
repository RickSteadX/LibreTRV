//! Allies through the registry (`libretrv_world::allies`): one comes beside its player, follows it
//! at its pace on the ground, stops, catches up and goes, and allies follow in their players'
//! session order.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use libretrv_content::tables::{DamageInfo, Modifier};
use libretrv_store::{AccountId, Actor, Store};
use libretrv_world::abilities::{AbilityInput, PickedBy};
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::allies::{Pace, walk_speed};
use libretrv_world::combat::Strike;
use libretrv_world::data::Data;
use libretrv_world::stats::{Granted, op};
use libretrv_world::{
    Outgoing, PlayerSeed, Position, Rotation, SessionId, WorldContent, WorldEvent,
};

use crate::common::{Harness, flat_hit, flat_worlds, mob, to, tuning};

/// The ally events among `events`.
fn ally_events(events: Vec<Outgoing>) -> Vec<Outgoing> {
    events
        .into_iter()
        .filter(|out| {
            matches!(
                out.event,
                WorldEvent::AllySpawned(_)
                    | WorldEvent::AllyMoved { .. }
                    | WorldEvent::AllyGone { .. }
            )
        })
        .collect()
}

/// Player `session` goes to `at` at `velocity`.
fn go(t: &mut Harness, session: u64, [x, y, z]: [f32; 3], velocity: [f32; 3]) {
    let at = Position::new(x, y, z);
    t.registry
        .move_player(SessionId(session), at, Rotation::default(), velocity)
        .unwrap();
}

/// Player `session` stands at `at`.
fn stand(t: &mut Harness, session: u64, at: [f32; 3]) {
    go(t, session, at, [0.0; 3]);
}

/// The horizontal speed of `velocity`.
fn speed(velocity: [f32; 3]) -> f32 {
    velocity[0].hypot(velocity[2])
}

#[test]
fn an_ally_comes_beside_its_player_keeps_its_pace_stops_and_catches_up() {
    // Off the plaza, whose fixture block is no ground.
    let mut t = Harness::new();
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    stand(&mut t, 1, [50.0, 32.0, 10.0]);
    stand(&mut t, 2, [-50.0, 32.0, 10.0]);
    let now = Instant::now();
    // Bob's ally comes first, under the lower id.
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (bobs, _) = t.registry.set_ally(SessionId(2), npc.clone(), now).unwrap();
    let (first, spawned) = t.registry.set_ally(SessionId(1), npc, now).unwrap();
    let [WorldEvent::AllySpawned(view)] = &to(&spawned, 1)[..] else {
        panic!("a spawn: {spawned:?}");
    };
    assert_eq!(view.position, [51.0, 32.0, 10.0]);
    // Standing near: nothing to do.
    assert!(ally_events(t.registry.tick(now)).is_empty());
    // The player walks ten blocks along +z at 7 blocks a second: the ally sets off towards it at
    // its speed, from its spawn's walk.
    go(&mut t, 1, [50.0, 32.0, 20.0], [0.0, 0.0, 7.0]);
    let set_off = ally_events(t.registry.tick(now));
    assert_eq!(set_off.len(), 2, "both players told");
    let WorldEvent::AllyMoved {
        velocity,
        pace,
        was,
        ..
    } = set_off[0].event
    else {
        panic!("a move");
    };
    assert_eq!((pace, was), (Pace::Match(7.0), Pace::Walk));
    assert!((speed(velocity) - 7.0).abs() < 1e-3, "{velocity:?}");
    // On its way the same heading and a speed within `speed_step` of its pace are not told
    // again; a bigger change of its player's speed is.
    go(&mut t, 1, [50.0, 32.0, 20.0], [0.0, 0.0, 7.3]);
    let on_its_way = t.registry.tick(now + Duration::from_millis(300));
    assert!(ally_events(on_its_way).is_empty());
    go(&mut t, 1, [50.0, 32.0, 20.0], [0.0, 0.0, 9.0]);
    let faster = ally_events(t.registry.tick(now + Duration::from_millis(400)));
    assert_eq!(faster.len(), 2, "both players told");
    assert!(
        matches!(
            faster[0].event,
            WorldEvent::AllyMoved {
                pace: Pace::Match(9.0),
                was: Pace::Match(7.0),
                ..
            }
        ),
        "{faster:?}"
    );
    // Its player stops short of it: it walks on, at a mob's walk, and stops within its keep-near.
    stand(&mut t, 1, [50.0, 32.0, 20.0]);
    let walking = ally_events(t.registry.tick(now + Duration::from_secs(1)));
    let WorldEvent::AllyMoved {
        velocity,
        pace: Pace::Walk,
        was: Pace::Match(_),
        ..
    } = walking[0].event
    else {
        panic!("a walk: {walking:?}");
    };
    let walk = walk_speed(Data::builtin());
    assert!((speed(velocity) - walk).abs() < 1e-3, "{velocity:?}");
    let arrived = ally_events(t.registry.tick(now + Duration::from_millis(1_600)));
    assert!(matches!(
        arrived[0].event,
        WorldEvent::AllyMoved {
            velocity: [0.0, 0.0, 0.0],
            pace: Pace::Stand,
            was: Pace::Walk,
            ..
        }
    ));
    let WorldEvent::AllyMoved { position, .. } = arrived[0].event else {
        unreachable!()
    };
    let away = speed([position[0] - 50.0, 0.0, position[2] - 20.0]);
    assert!(away <= tuning().allies.keep_near, "{away}");
    // Both players teleport far away: each ally is put back beside its player at once, in their
    // sessions' order, not by id.
    stand(&mut t, 1, [200.0, 32.0, 20.0]);
    stand(&mut t, 2, [-200.0, 32.0, 20.0]);
    let caught = ally_events(t.registry.tick(now + Duration::from_secs(2)));
    assert!(matches!(
        caught[0].event,
        WorldEvent::AllyMoved {
            position: [201.0, 32.0, 20.0],
            pace: Pace::Stand,
            ..
        }
    ));
    assert!(matches!(caught[2].event, WorldEvent::AllyMoved { ally, .. } if Some(ally) == bobs));
    // A new choice takes the old one away first; none takes it away.
    let npc = Some("collections/pet/zq2_npc".to_owned());
    let (second, changed) = t.registry.set_ally(SessionId(1), npc, now).unwrap();
    let changed = to(&changed, 1);
    assert!(matches!(changed[0], WorldEvent::AllyGone { ally, .. } if Some(ally) == first));
    assert!(matches!(changed[1], WorldEvent::AllySpawned(_)));
    let (_, gone) = t.registry.set_ally(SessionId(1), None, now).unwrap();
    assert!(matches!(
        to(&gone, 1)[..],
        [WorldEvent::AllyGone { ally, .. }] if Some(ally) == second
    ));
}

/// A player in the air is followed on the ground under it; left farther than `catch_up` behind,
/// its ally is made anew beside it in the air, under a new id (OBSERVED, the Radiant Ruins
/// capture), and set down on the ground once she stands.
#[test]
fn an_ally_follows_a_flying_player_on_the_ground_and_is_made_anew_when_left_behind() {
    let mut t = Harness::new();
    let alice = t.account("alice");
    t.join(1, alice);
    stand(&mut t, 1, [50.0, 32.0, 10.0]);
    let now = Instant::now();
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (first, _) = t.registry.set_ally(SessionId(1), npc, now).unwrap();
    // She glides off, high, within the catch-up: it sets off at her pace on the ground.
    go(&mut t, 1, [50.0, 52.0, 30.0], [0.0, -2.0, 12.0]);
    let set_off = to(&ally_events(t.registry.tick(now)), 1);
    assert!(
        matches!(
            set_off[..],
            [WorldEvent::AllyMoved {
                position: [51.0, 32.0, 10.0],
                pace: Pace::Match(12.0),
                ..
            }]
        ),
        "{set_off:?}"
    );
    // She glides on, far past it: it goes, and a new one comes beside her, at her height.
    go(&mut t, 1, [50.0, 52.0, 90.0], [0.0, -2.0, 12.0]);
    let remade = to(
        &ally_events(t.registry.tick(now + Duration::from_millis(500))),
        1,
    );
    let [
        WorldEvent::AllyGone { ally: gone, .. },
        WorldEvent::AllySpawned(view),
    ] = &remade[..]
    else {
        panic!("the old one gone, a new one: {remade:?}");
    };
    assert_eq!(Some(*gone), first);
    assert_ne!(Some(view.ally), first);
    assert_eq!(view.position, [51.0, 52.0, 90.0]);
    assert_eq!(
        t.registry.ally_of(SessionId(1), now).map(|ally| ally.ally),
        Some(view.ally)
    );
    // She lands: it is set down on the ground beside her.
    stand(&mut t, 1, [50.0, 32.0, 90.0]);
    let caught = to(
        &ally_events(t.registry.tick(now + Duration::from_millis(700))),
        1,
    );
    assert!(
        matches!(
            caught[..],
            [WorldEvent::AllyMoved {
                position: [51.0, 32.0, 90.0],
                pace: Pace::Stand,
                ..
            }]
        ),
        "{caught:?}"
    );
}

#[test]
fn a_players_leave_takes_its_ally_away_where_it_stood_at_the_last_tick() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    stand(&mut t, 1, [10.0, 40.0, 10.0]);
    // Well after the wall clock, even on a slow run.
    let t0 = Instant::now() + Duration::from_secs(10);
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (ally, _) = t.registry.set_ally(SessionId(1), npc, t0).unwrap();
    // The player walks ten blocks along +z: the ally sets off, and is still on its way at the
    // last tick before the leave.
    stand(&mut t, 1, [10.0, 40.0, 20.0]);
    let set_off = ally_events(t.registry.tick(t0 + Duration::from_millis(40)));
    let WorldEvent::AllyMoved {
        position: p,
        velocity: v,
        ..
    } = set_off[0].event
    else {
        panic!("a move: {set_off:?}");
    };
    assert!(ally_events(t.registry.tick(t0 + Duration::from_millis(240))).is_empty());
    let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let [
        WorldEvent::AllyGone {
            ally: gone,
            position,
        },
        WorldEvent::PlayerDespawned { .. },
    ] = to(&departure.events, 2)[..]
    else {
        panic!("the ally, then its player: {:?}", departure.events);
    };
    assert_eq!(Some(gone), ally);
    for axis in 0..3 {
        let stood = p[axis] + v[axis] * 0.2;
        assert!((position[axis] - stood).abs() < 1e-4, "{position:?}");
    }
}

/// Final Fairy on the install's prefabs: its bar tells the six a switch told (OBSERVED S1, 2 of 2).
#[test]
fn final_fairy_runs_on_the_installs_prefabs() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = WorldContent::from_install(&install, "en").expect("its content");
    let content = std::sync::Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, content, Box::new(factory));
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    let revamp = |name: &str| format!("abilities/adventurer/revamp/{name}");
    let bar = [
        "basic_attack",
        "boomerang",
        "bomb",
        "passive_dummy",
        "fairy_familiar",
    ];
    let worn: Vec<(u64, String)> = (1u64..).zip(bar.map(revamp)).collect();
    let t0 = Instant::now() + Duration::from_secs(10);
    let told = |events: &[Outgoing]| -> BTreeSet<String> {
        let added = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectAdded { prefab, .. } => Some(prefab),
            _ => None,
        });
        added.collect()
    };
    let worn = t.registry.wear(SessionId(1), worn, Vec::new(), t0);
    let six = [
        "basic_attack_ability_effect",
        "boomerang_ability_effect",
        "bomb_ability_effect",
        "passive_effect",
        "basic_attack_melee_third_combo",
        "boomerang_effect_stun_spawner",
    ];
    assert_eq!(told(&worn), six.map(revamp).into());
    let came = ally_events(t.registry.tick(t0 + Duration::from_millis(40)));
    assert_eq!(to(&came, 2).len(), 1, "{came:?}");
    let admin = Actor::Admin { uid: 1000, pid: 1 };
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, admin, hub, true, None)
        .unwrap();
    let lethal = flat_hit(1_000_000_000);
    let blow = t0 + Duration::from_millis(50);
    t.registry
        .strike(SessionId(2), Strike::Ability, Some(&lethal), blow, &|_| {
            true
        })
        .unwrap();
    let events = t.registry.tick(t0 + Duration::from_millis(80));
    let payload = [
        "passive_effect_shield",
        "passive_effect_heal",
        "passive_effect_npc_hide",
    ];
    assert_eq!(told(&events), payload.map(revamp).into());
    let health = t.registry.player_health(SessionId(1)).unwrap();
    assert!(health.now / health.max >= 0.5, "the heal");
    let gone = |event: &WorldEvent| matches!(event, WorldEvent::AllyGone { .. });
    assert!(to(&events, 2).iter().any(gone), "the familiar goes");
}

/// The Boomeranger's keys and catches run on the install's own prefabs.
#[test]
fn the_boomerangers_keys_and_catches_run_on_the_installs_prefabs() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = WorldContent::from_install(&install, "en").expect("its content");
    let content = std::sync::Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, content.clone(), Box::new(factory));
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    let mut seed = PlayerSeed::new(alice);
    // What a bullet's speed is multiplied by.
    seed.base_stats[27] = 1.0;
    let (me, viewer) = (SessionId(1), 2);
    t.registry.join_hub(&mut t.store, me, seed).unwrap();
    t.join(viewer, bob);
    stand(&mut t, 1, [50.0, 32.0, 10.0]);
    let revamp = |name: &str| format!("abilities/adventurer/revamp/{name}");
    let at = {
        let t0 = Instant::now() + Duration::from_secs(10);
        move |ms: u64| t0 + Duration::from_millis(ms)
    };
    let bar = ["basic_attack", "boomerang", "bomb", "passive_dummy"];
    let worn: Vec<(u64, String)> = (1u64..).zip(bar.map(revamp)).collect();
    t.registry
        .wear(me, worn, vec![revamp("boomerang_bow")], at(0));
    t.registry.switch_cooldowns(me, &[revamp("bomb_bow")]);
    let (origin, direction) = ([50.0, 33.0, 10.0], [0.0, 0.0, 1.0]);
    let run = |t: &mut Harness, name: &str, counter, ms, shot: AbilityInput| {
        let picked = AbilityInput::Picked {
            item: 77,
            counter,
            path: revamp(name),
            hit: ShotHit::Full,
            picker: PickedBy {
                item: 55,
                path: revamp("boomerang"),
                fuel: None,
            },
        };
        t.registry.ability_input(me, picked, at(ms));
        let mut told = t.registry.ability_input(me, shot, at(ms));
        let end = AbilityInput::End {
            counter,
            path: revamp(name),
            until: None,
        };
        told.extend(t.registry.ability_input(me, end, at(ms)));
        told
    };
    let ticks = |t: &mut Harness, from: u64, until: u64| -> Vec<WorldEvent> {
        let events = (from..=until)
            .step_by(40)
            .flat_map(|ms| t.registry.tick(at(ms)));
        let events: Vec<Outgoing> = events.collect();
        to(&events, 1)
    };
    let turned = |event: &&WorldEvent| matches!(event, WorldEvent::BulletTurned { .. });
    let cut =
        |event: &&WorldEvent| matches!(event, WorldEvent::CooldownChanged { charges: None, .. });
    let born = |told: &[WorldEvent], name: &str| {
        let is = |event: &&WorldEvent| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == revamp(name));
        told.iter().filter(is).count()
    };
    let added = |told: &[WorldEvent], name: &str| {
        let is = |event: &&WorldEvent| matches!(event, WorldEvent::EffectAdded { prefab, .. } if *prefab == revamp(name));
        told.iter().filter(is).count()
    };

    // The fan.
    let fan = AbilityInput::FanShot {
        item: 77,
        path: revamp("boomerang_bow"),
        counter: 1,
        origin,
        direction,
    };
    let mut told = to(&run(&mut t, "boomerang_bow", 1, 40, fan), 1);
    told.extend(ticks(&mut t, 80, 1_200));
    assert_eq!(told.iter().filter(turned).count(), 3, "{told:?}");
    assert_eq!(born(&told, "boomerang_explosion"), 3, "{told:?}");
    for buff in [
        "boomerang_effect_movementspeed_buff",
        "boomerang_effect_attackspeed_buff",
    ] {
        assert_eq!(added(&told, buff), 1, "{buff}: {told:?}");
    }

    // A hold's fifth shot cuts the bomb and the boomerang, the four before it nothing.
    let hold = AbilityInput::Picked {
        item: 77,
        counter: 2,
        path: revamp("basic_attack_bow"),
        hit: ShotHit::Full,
        picker: PickedBy {
            item: 56,
            path: revamp("basic_attack"),
            fuel: None,
        },
    };
    t.registry.ability_input(me, hold, at(1_200));
    let cuts: Vec<usize> = (1..=5)
        .map(|shot| {
            let fired = AbilityInput::Shot {
                counter: 2,
                origin,
                direction,
            };
            let told = t.registry.ability_input(me, fired, at(1_200 + shot * 200));
            to(&told, 1).iter().filter(cut).count()
        })
        .collect();
    assert_eq!(cuts, [0, 0, 0, 0, 2]);
    let end = AbilityInput::End {
        counter: 2,
        path: revamp("basic_attack_bow"),
        until: None,
    };
    t.registry.ability_input(me, end, at(2_240));

    // The third swing's key: a cyclone with the buff, then a cyclone alone.
    let burst = |t: &mut Harness, ms| to(&t.registry.text_key(me, "VFX_burst", at(ms)), 1);
    let first = burst(&mut t, 2_300);
    let cyclone = "basic_melee_cyclone_damage";
    let buff = "basic_melee_effect_stats";
    assert_eq!(born(&first, cyclone), 1, "{first:?}");
    assert_eq!(added(&first, buff), 1, "{first:?}");
    let second = burst(&mut t, 2_500);
    assert_eq!(born(&second, cyclone), 1, "{second:?}");
    assert_eq!(added(&second, buff), 0, "{second:?}");

    // A melee boomerang turns, then its catch cuts what cools.
    let shot = AbilityInput::Shot {
        counter: 3,
        origin,
        direction,
    };
    let mut told = to(&run(&mut t, "boomerang_melee", 3, 2_600, shot), 1);
    told.extend(ticks(&mut t, 2_640, 5_800));
    let turn = told
        .iter()
        .position(|event| turned(&event))
        .expect("the turn");
    let catch = told.iter().rposition(|event| cut(&event));
    assert!(catch.is_some_and(|catch| catch > turn), "{told:?}");
}

/// The install's content, its test harness with Alice (1) and Bob (2) in its hub, the clock well
/// after the wall clock and Alice's account; `None` without `TRV_INSTALL`.
fn installed() -> Option<(Harness, std::sync::Arc<WorldContent>, Instant, AccountId)> {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return None;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = WorldContent::from_install(&install, "en").expect("its content");
    let content = std::sync::Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, std::sync::Arc::clone(&content), Box::new(factory));
    let (alice, bob) = (t.account("alice"), t.account("bob"));
    t.join(1, alice);
    t.join(2, bob);
    Some((t, content, Instant::now() + Duration::from_secs(10), alice))
}

/// The prefabs whose `EffectAdded` `events` tell session `session`.
fn added(events: &[Outgoing], session: u64) -> BTreeSet<String> {
    let added = to(events, session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded { prefab, .. } => Some(prefab),
            _ => None,
        });
    added.collect()
}

/// Bob's PvP hit of `amount` on Alice at `at`, landed by the tick after.
fn bob_hits_alice(t: &mut Harness, amount: i64, at: Instant) -> Vec<Outgoing> {
    let admin = Actor::Admin { uid: 1000, pid: 1 };
    let hub = t.hub;
    t.registry
        .set_pvp(&mut t.store, admin, hub, true, None)
        .unwrap();
    // Of type 0, which the barrier's shield takes (a default hit's −1 is its dealer's class's).
    let hit = DamageInfo {
        damage_type: 0,
        ..flat_hit(amount)
    };
    let struck = t
        .registry
        .strike(SessionId(2), Strike::Ability, Some(&hit), at, &|_| true);
    let mut events = struck.unwrap().events;
    events.extend(t.registry.tick(at + Duration::from_millis(40)));
    t.registry
        .set_pvp(&mut t.store, admin, hub, false, None)
        .unwrap();
    events
}

/// An ally's list runs on the install's prefabs (FACT, the install): the Pirate Cat's Minor Life
/// Steal heals its player 1 % of its most at each hit it deals, and Ally Up makes the chosen ally
/// big for five minutes, its own size after.
#[test]
fn an_allys_life_steal_heals_its_player_and_ally_up_makes_it_big_for_its_time() {
    const ALLY: &str = "collections/pet/cat_pirate";
    const ALLY_UP: &str = "item/consumable/ally_big";
    let Some((mut t, content, t0, account)) = installed() else {
        return;
    };
    // Her cooldowns run one second a second, as a class's base stats give (CooldownSpeed 100).
    let speed = Modifier {
        stat: 18,
        op: op::ADD,
        amount: 100.0,
        label: "testspeed".into(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    t.registry
        .set_granted(SessionId(1), Granted::Chosen, vec![speed])
        .unwrap();
    let worn = t
        .registry
        .wear(SessionId(1), vec![(1, ALLY.to_owned())], Vec::new(), t0);
    assert!(
        added(&worn, 1).contains("abilities/equipment/onhit_heal_low"),
        "{worn:?}"
    );
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    bob_hits_alice(&mut t, (max / 2.0) as i64, t0 + Duration::from_millis(40));
    let health = |t: &Harness| t.registry.player_health(SessionId(1)).unwrap().now;
    let hurt = health(&t);
    assert!(hurt < max, "{hurt} of {max}");
    let t1 = t0 + Duration::from_secs(1);
    t.registry
        .spawn_mobs(SessionId(1), mob("fae", 1e9), 1, t1)
        .unwrap();
    // A hit a second, the world ticking between them.
    let mut healed = Vec::new();
    for second in [1, 2] {
        let at = t1 + Duration::from_secs(second);
        let before = health(&t);
        let hit = flat_hit(10);
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&hit), at, &|_| false);
        struck.unwrap();
        for ms in (40..1_000).step_by(40) {
            t.registry.tick(at + Duration::from_millis(ms));
        }
        healed.push((health(&t) - before) / max);
    }
    for share in healed {
        assert!(
            (0.0095..0.0125).contains(&share),
            "a hit healed {share} of her most"
        );
    }

    // Ally Up: her chosen ally grows by its roll, ×1.75 (or the jackpot's ×2.75), for 300 s.
    let npc = content.items.get(ALLY).and_then(|def| def.ally_npc.clone());
    let t2 = t1 + Duration::from_secs(10);
    let (ally, _) = t.registry.set_ally(SessionId(1), npc.clone(), t2).unwrap();
    let ally = ally.unwrap();
    let given = [libretrv_world::ItemStack::new(ALLY_UP, 1)];
    t.registry
        .grant_items(&mut t.store, account, &given, &[])
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let (.., slot) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == ALLY_UP)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    let used = t.registry.use_effect_item(SessionId(1), item, t2).unwrap();
    assert!(
        used.iter()
            .any(|out| matches!(out.event, WorldEvent::ConsumableUsed { .. }))
    );
    let base = content
        .prefabs
        .get(npc.as_deref().unwrap())
        .and_then(|p| p.scale)
        .unwrap_or(1.0);
    let scaled = |events: &[Outgoing]| -> Vec<f32> {
        let scales = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::Scaled { entity, scale, .. } if entity == ally => Some(scale / base),
            _ => None,
        });
        scales.collect()
    };
    // The pulse's first fire comes with the use; its next ones a second apart refresh the roll.
    let mut grown = scaled(&used);
    for ms in (40..=8_000).step_by(40) {
        grown.extend(scaled(&t.registry.tick(t2 + Duration::from_millis(ms))));
    }
    let first = grown.first().copied();
    assert!(
        first.is_some_and(|f| (f - 1.75).abs() < 1e-3 || (f - 2.75).abs() < 1e-3),
        "{grown:?}"
    );
    // A newcomer is shown it big.
    let shown = t
        .registry
        .show_allies(SessionId(2), t2 + Duration::from_secs(9))
        .unwrap();
    assert_eq!(
        scaled(&shown).last().copied(),
        grown.last().copied(),
        "{shown:?}"
    );
    // Its five minutes from the pulse's last fire, then its own size.
    let mut after = Vec::new();
    for s in [200, 300, 307, 310] {
        after.extend(scaled(&t.registry.tick(t2 + Duration::from_secs(s))));
    }
    assert_eq!(after.last().copied(), Some(1.0), "{after:?}");
}

/// Warm Fuzzy Feeling adds 1 to its player's counter 132, `EventsDailyLeaderboard` (FACT, the
/// install's 0x810), and the Empyrean Barrier's shield, put on 15 s after it is worn, cuts a hit
/// by a tenth and goes once the hits reach a quarter of its holder's most (FACT, the install).
#[test]
fn warm_fuzzy_counts_and_the_empyrean_barrier_breaks_at_its_capacity() {
    const FUZZY: &str = "item/consumable/happiness";
    const BARRIER: &str = "item/gem/large/opal_empyrean_barrier_t110";
    const SHIELD: &str = "abilities/gems/empyrean_barrier_shield";
    let Some((mut t, _, t0, account)) = installed() else {
        return;
    };
    let given = [libretrv_world::ItemStack::new(FUZZY, 1)];
    t.registry
        .grant_items(&mut t.store, account, &given, &[])
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let (.., slot) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == FUZZY)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    let used = t.registry.use_effect_item(SessionId(1), item, t0).unwrap();
    let counted = to(&used, 1).into_iter().filter_map(|event| match event {
        WorldEvent::MetricAdded { metric, amount, .. } => Some((metric, amount)),
        _ => None,
    });
    assert_eq!(counted.collect::<Vec<_>>(), [(132, 1)]);

    t.registry
        .wear(SessionId(1), vec![(1, BARRIER.to_owned())], Vec::new(), t0);
    let mut shield = None;
    for ms in (40..=16_000).step_by(40) {
        let events = t.registry.tick(t0 + Duration::from_millis(ms));
        for event in to(&events, 1) {
            if let WorldEvent::EffectAdded { effect, prefab, .. } = event
                && prefab == SHIELD
            {
                shield = shield.or(Some(effect));
            }
        }
    }
    let shield = shield.expect("the shield at 15 s");
    let health = |t: &Harness| t.registry.player_health(SessionId(1)).unwrap();
    let (before, max) = (health(&t).now, health(&t).max);
    let at = t0 + Duration::from_secs(17);
    let hit = (max * 0.2) as i64;
    let events = bob_hits_alice(&mut t, hit, at);
    let took = before - health(&t).now;
    assert!(
        (took - (hit as f64 * 0.9).trunc()).abs() <= 1.0,
        "took {took} of {hit}"
    );
    let gone = |events: &[Outgoing]| {
        (to(events, 1).into_iter())
            .any(|e| matches!(e, WorldEvent::EffectRemoved { effect, .. } if effect == shield))
    };
    assert!(!gone(&events), "a fifth of her most leaves it");
    let events = bob_hits_alice(&mut t, hit, at + Duration::from_secs(1));
    assert!(gone(&events), "two fifths break it: {events:?}");
}
