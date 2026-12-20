//! Combat: swings, strikes, death saves, PvP and health.

use super::*;

/// Whether `message` is an own update of the player's counters, which a tick sends a second
/// after they changed (the `tally` module).
fn counters_told(message: &RawMessage) -> bool {
    let run = message.field(1).and_then(|field| field.value.as_bytes());
    let update = run.and_then(|run| libretrv_entity::UpdateView::parse(run).ok());
    message.type_id == wire::WorldEntityUpdate::TYPE_ID
        && update.is_some_and(|update| update.component(protocol::METRICS_COMPONENT).is_some())
}

#[test]
fn swings_kill_and_remove_mob() {
    let combat = tuning().combat.clone();
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let mob = fae_beside(&mut f, alice);
    // Alice steps west of it, within reach.
    f.moved(1, [mob[0] - 1.5, mob[1], mob[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let east = std::f32::consts::FRAC_PI_2;
    // A class ability, a shot along +x, then swings facing it.
    let mut hits = 0;
    loop {
        let strike = match hits {
            0 => Strike::Ability,
            1 => Strike::Shot {
                origin: [mob[0] - 1.5, mob[1] + 1.5, mob[2]],
                direction: [1.0, 0.0, 0.0],
            },
            _ => Strike::Swing { yaw: Some(east) },
        };
        assert_eq!(
            f.host.strike(&mut f.store, SessionId(1), strike, None, now),
            1
        );
        hits += 1;
        let (own_frames, seen_frames) = (drain_frames(&mut to_alice), drain_frames(&mut to_bob));
        let (own, seen) = (names(&own_frames[0]), names(&seen_frames[0]));
        let died = own.contains(&"PlayDyingEffects".to_owned());
        // A kill's experience follows the kill for the killer and for Bob near it, each its own:
        // GrantExperience and the class progression (libretrv_world::progress).
        for frames in [&own_frames, &seen_frames] {
            assert_eq!(frames.len(), if died { 2 } else { 1 });
            if died {
                let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
                assert_eq!(names(&frames[1]), ["GrantExperience", update.as_str()]);
            }
        }
        let shown: &[&str] = if died {
            &["SetHealthLocal", "DamageReceived", "PlayDyingEffects"]
        } else {
            &["SetHealthLocal", "DamageReceived"]
        };
        // The attacker gets the numbers, the others only the mob's events; updates last.
        assert_eq!(&seen[..shown.len()], shown);
        assert_eq!(&own[..shown.len()], shown);
        assert_eq!(
            own[shown.len()..shown.len() + 2],
            ["QueueCombatText", "OnDamageDealt"]
        );
        assert_eq!(own.len(), seen.len() + 2);
        let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
        assert!(seen[shown.len()..].iter().all(|name| *name == update));
        if died {
            break;
        }
        assert!(hits < 10, "still alive");
    }
    // The dead mob goes away remove_after_death after the blow.
    f.host.think(&mut f.store, now + combat.remove_after_death);
    for reader in [&mut to_alice, &mut to_bob] {
        let gone: Vec<u64> = drain(reader)
            .iter()
            .filter_map(reading::parse_object_despawn)
            .collect();
        assert_eq!(gone, [FIRST_ID + 2 * f.starters()]);
    }
    assert_eq!(f.host.whereabouts(alice).unwrap().objects, 0);
}

#[test]
fn no_death_hit_knocks_out() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    f.host.set_player_death(false);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(2, [2.0, 0.0, 0.0]);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let start = Instant::now();
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    for k in 0..12 {
        // Each past the last one's hit window.
        let now = start + tuning().combat.hit_window * k;
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        let frames = drain_frames(&mut to_bob);
        if frames.len() == 2 {
            // Bob's health shows 1, then comes back in full, and he is sent to the spawn.
            assert_eq!(set_health(&frames[0][0]), Some((42, 1)));
            assert_eq!(
                names(&frames[1]),
                [update.as_str(), "SetHealthLocal", "TeleportTo"]
            );
            assert_eq!(set_health(&frames[1][1]), Some((42, 1000)));
            return;
        }
    }
    panic!("no knockout within twelve hits");
}

/// A strike hits with its ability's damage and the striker's stats.
#[test]
fn strike_uses_ability_and_stats() {
    use libretrv_content::tables::{BlockAttacks, DamageInfo};
    let knight = DamageInfo {
        flat: 150,
        damage_type: 0,
        factor: 4.55,
        critical: 1.0,
        ..DamageInfo::DEFAULT
    };
    let players = crate::world::content::PlayerBuilder::synthetic().with_attacks(
        BlockAttacks::default()
            .with_damage([
                ("abilities/zq/swing", knight),
                ("abilities/zq/icicle", DamageInfo::DEFAULT),
            ])
            .with_harmless(["abilities/zq/heal"]),
    );
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
    f.host.set_player_health(1000.0);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let mut bobs_health = |f: &mut Fixture, ability: &[u8], at: Instant| {
        let hits = f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Ability,
            Some(ability),
            at,
        );
        assert_eq!(hits, 1);
        drain_frames(&mut to_bob)
            .iter()
            .flatten()
            .find_map(set_health)
            .map(|(_, health)| health)
    };
    assert_eq!(
        bobs_health(&mut f, b"Abilities/ZQ/Swing", now),
        Some(1000 - 605)
    );
    // A heal hurts nobody: no strike at all.
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Ability,
            Some(b"abilities/zq/heal"),
            now
        ),
        0
    );
    // An attack of nothing trvd reads, past the swing's hit window: twice player_damage and the
    // base's 100, the 395 Bob has left at most.
    let later = now + tuning().combat.hit_window;
    assert_eq!(bobs_health(&mut f, b"abilities/zq/icicle", later), Some(0));
}

#[test]
fn death_save_in_one_frame() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_carol, _) = f.join(3, carol, 43);
    f.step(2, [2.0, 0.0, 0.0]);
    f.step(3, [0.0, 90.0, 0.0]);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_bob);
    let start = Instant::now();
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    for k in 0..10 {
        drain(&mut to_alice);
        drain(&mut to_carol);
        // Each past the last one's hit window.
        let now = start + tuning().combat.hit_window * k;
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
        let hit = drain_frames(&mut to_bob).remove(0);
        if !names(&hit).iter().any(|name| name == "OnDeathSave") {
            continue;
        }
        assert_eq!(
            names(&hit),
            [
                "SetHealthLocal",
                "SetHealthLocal",
                "DamageReceived",
                "CancelFishing",
                "OnDeathSave",
                update.as_str()
            ]
        );
        assert_eq!(set_health(&hit[0]), Some((42, 0)));
        assert_eq!(set_health(&hit[1]), Some((42, 1)));
        // Who only sees him gets the two healths and the hit, not the save.
        let seen = drain_frames(&mut to_carol).remove(0);
        assert_eq!(
            names(&seen),
            [
                "SetHealthLocal",
                "SetHealthLocal",
                "DamageReceived",
                "CancelFishing"
            ]
        );
        return;
    }
    panic!("no save within ten hits");
}

#[test]
fn pvp_players_kill_and_respawn() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // A hidden puppet beside Alice too: never a target of a client's attack.
    let (mut to_carol, _) = f.join_seat(3, carol, 43, Seat::Puppet { visible: false });
    f.step(2, [2.0, 0.0, 0.0]);
    f.step(3, [0.0, 0.0, 2.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    drain(&mut to_carol);
    let now = Instant::now();
    // PvP on: the ability, which trvd knows no damage of, costs Bob twice its flat amount and
    // trvd's base physical damage of 100, through his incoming factor of 1: 660.
    let hub = f.hub;
    assert!(
        f.host
            .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
            .unwrap()
    );
    assert_eq!(
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, now),
        1
    );
    let hit = drain_frames(&mut to_bob).remove(0);
    assert_eq!(
        names(&hit),
        ["SetHealthLocal", "DamageReceived", "CancelFishing"]
    );
    let (entity, health) = set_health(&hit[0]).unwrap();
    assert_eq!(entity, 42);
    assert_eq!(health, 340);
    assert_eq!(
        names(&drain_frames(&mut to_alice).remove(0)),
        [
            "SetHealthLocal",
            "DamageReceived",
            "CancelFishing",
            "QueueCombatText",
            "OnDamageDealt"
        ]
    );
    // The hidden puppet sees Bob's hit, as puppets see everyone, but takes none.
    assert!(
        drain(&mut to_carol)
            .iter()
            .all(|message| set_health(message).is_none_or(|(entity, _)| entity != 43)),
        "the hidden puppet was not hit"
    );

    // More hits until a death. Bob's own client gets the hit, then the dying effects,
    // OnPlayerDeath, his tombstone's spawn and the death update, with no death screen event.
    // Alice gets the hit with her numbers, then the same with the shared part of the update.
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let spawned = format!("0x{:08X}", wire::WorldSpawnEntity::TYPE_ID);
    let gone = format!("0x{:08X}", wire::WorldEntityPosition::TYPE_ID);
    let died_frame = [
        "PlayDyingEffects",
        "OnPlayerDeath",
        spawned.as_str(),
        update.as_str(),
    ];
    let (mut died, mut at) = (false, now);
    for _ in 0..10 {
        at += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(1), Strike::Ability, None, at);
        let frames = drain_frames(&mut to_bob);
        if frames.len() == 2 {
            assert_eq!(
                names(&frames[0]),
                ["SetHealthLocal", "DamageReceived", "CancelFishing"]
            );
            assert_eq!(set_health(&frames[0][0]), Some((42, 0)));
            assert_eq!(names(&frames[1]), died_frame);
            let seen = drain_frames(&mut to_alice);
            assert_eq!(seen.len(), 2);
            assert_eq!(names(&seen[1]), died_frame);
            died = true;
            break;
        }
        drain(&mut to_alice);
    }
    assert!(died, "no death within ten hits");
    // His gate stays open: the next tick tells him nothing of it.
    f.host.think(&mut f.store, at + mobs::TICK);
    let mut ticked = drain_frames(&mut to_bob);
    ticked.retain(|frame| !frame.iter().all(counters_told));
    assert!(ticked.is_empty(), "{ticked:?}");
    drain(&mut to_alice);
    // His respawn, in three frames: the gate's f0 back; the tombstone gone and the teleport; he
    // lives again, his mask put back and his health bar full. Alice sees him live again and the
    // tombstone go.
    f.host.respawn(SessionId(2));
    let back = drain_frames(&mut to_bob);
    let back: Vec<Vec<String>> = back.iter().map(|frame| names(frame)).collect();
    assert_eq!(
        back,
        [
            vec![update.clone()],
            vec![gone.clone(), "TeleportTo".to_owned()],
            vec![
                "OnPlayerResurrect".to_owned(),
                "SetHealthLocal".to_owned(),
                update.clone(),
                update.clone()
            ],
        ]
    );
    let seen: Vec<Vec<String>> = drain_frames(&mut to_alice)
        .iter()
        .map(|frame| names(frame))
        .collect();
    assert_eq!(
        seen,
        [
            vec![
                "OnPlayerResurrect".to_owned(),
                update.clone(),
                update.clone()
            ],
            vec![gone.clone()],
        ]
    );

    // The switch is stored: a restarted host has it.
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let (again, _) = WorldHost::start(
        &mut f.store,
        content,
        synthetic(),
        classes,
        None,
        None,
        AdventureGrounds::blank(),
        None,
        EntityIds::new(FIRST_ID),
    )
    .unwrap();
    assert!(again.pvp(hub));
}

#[test]
fn players_have_health_on_entry() {
    // Before the server sets the entry content's maximum: trvd's base stats' maximum.
    let mut f = Fixture::new();
    let base = f64::from(BaseStats::of(Data::builtin()).max_health());
    assert_eq!(f.host.player_health(), base);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    // Each player's health is libretrv-world's.
    let full = |f: &Fixture, session: u64| {
        let health = f.host.registry().player_health(SessionId(session)).unwrap();
        (health.now == health.max).then_some(health.max)
    };
    assert_eq!(full(&f, 1), Some(base));
    // A maximum that is not finite and positive changes nothing; another one holds from the
    // next entry on.
    for refused in [f64::NAN, f64::INFINITY, 0.0, -5.0] {
        f.host.set_player_health(refused);
        assert_eq!(f.host.player_health(), base);
    }
    f.host.set_player_health(base / 2.0);
    f.join(2, bob, 42);
    assert_eq!(full(&f, 2), Some(base / 2.0));
    assert_eq!(full(&f, 1), Some(base));
}

#[test]
fn power_rank_follows_class_level() {
    // trvd's base power rank is 0, as officially; the class level gives 15 a level, and this
    // content's items and collectables give none.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(15));
}

#[test]
fn player_health_regens_after_hits() {
    let mut f = Fixture::new();
    // A maximum of 100, so that the hub mob's small hits outrun her 1 % a regen period.
    f.host.set_player_health(100.0);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
    drain(&mut to_alice);
    // Three seconds next to it: it swings, and each hit costs its attack's level 0 physical
    // damage, 6, times 1 times its stat 12, 0.95 (mob_tiers.yaml), 5 whole, and no share.
    let start = Instant::now();
    let mut now = start;
    let mut healths = Vec::new();
    while now < start + Duration::from_secs(3) {
        now += mobs::TICK;
        f.host.think(&mut f.store, now);
        for frame in drain_frames(&mut to_alice) {
            // A hit's four events, in the tick's frame.
            let hit: Vec<_> = frame
                .into_iter()
                .skip_while(|m| set_health(m).is_none())
                .collect();
            if let Some((41, health)) = hit.first().and_then(set_health) {
                assert_eq!(
                    names(&hit[..4]),
                    [
                        "SetHealthLocal",
                        "DamageReceived",
                        "CancelFishing",
                        "OnDamageDealt"
                    ]
                );
                healths.push(health);
            }
        }
    }
    assert!(healths.len() >= 2, "{healths:?}");
    assert_eq!(healths[0], 95);
    // Far away, health comes back, told as health updates, up to the maximum.
    f.moved(1, [mob[0] + 200.0, mob[1], mob[2]]);
    let mut regen = Vec::new();
    let until = now + tuning().combat.regen_period * 20;
    while now < until {
        now += mobs::TICK;
        f.host.think(&mut f.store, now);
        regen.extend(
            drain(&mut to_alice)
                .iter()
                .filter_map(reading::parse_health_update)
                .filter(|(entity, _)| *entity == 41)
                .map(|(_, health)| health),
        );
    }
    assert_eq!(regen.last(), Some(&100.0));
}
