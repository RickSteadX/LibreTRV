//! The pirate lord's shells.

use super::*;

/// The Pirate Lord's passive on Alice, a mob 4 blocks along +x, Bob far off. A dealt hit's
/// trigger (f4 30 s) puts a `Basic` spawner on the victim, f9 0 and f12 1. Its shell falls from 5
/// above at 15 and blasts as her hit. The rig, Alice, the mob and the paths' maker.
fn pirate_lord_rig() -> (Rig, EntityId, EntityId) {
    use libretrv_content::tables::BoneLaunch;
    let path = |name: &str| prefab_key(&format!("abilities/test/pl_{name}"));
    let hears = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        on_holder: false,
        cooldown: 30.0,
        // Cast by its holder (s1.f6 true), as the Pirate Lord's.
        ..hearing(by_holder(&path("spawner")))
    });
    let mut spawner = spawner(&path("spawner"), &path("shell"), &[]);
    if let Some(EffectDetail::Spawn(spawn)) = spawner.effect.as_mut().map(|e| &mut e.detail) {
        // The Pirate Lord's: f9 0, no stats, 5 up and 15 down.
        (spawn.flags[1], spawn.stats, spawn.offset) = (false, Vec::new(), [0.0, 5.0, 0.0]);
        spawn.launch = Some(BoneLaunch {
            velocity: [0.0, -15.0, 0.0],
            factor: [1.0; 2],
            yaw: [0.0; 2],
            level: false,
        });
    }
    let nothing = DamageParameters {
        hit: DamageInfo::DEFAULT,
        on_hit: String::new(),
        second_effect: String::new(),
    };
    let mut shell = projectile(&path("shell"), 0x40F, None, nothing, -14.0);
    shell.spawner = Some(Box::new(Spawner {
        prefab: path("blast"),
        ..Spawner::default()
    }));
    let prefabs = vec![
        projectile(
            BULLET,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            hit(1, ""),
            0.0,
        ),
        effect(&path("hears"), 0x12C, -1.0, &[], hears),
        spawner,
        shell,
        explosion(&path("blast"), typed("")),
    ];
    let mut rig = Rig::preferring(vec![shooter(30.0, 1.0)], prefabs, Some(0));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = PHYSICAL;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(unhurt_standing_mob(), 4.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    rig.outside(0, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("hears"), Via::Hit, now)
    });
    (rig, alice, mob)
}

/// The shells `ticks` told session 1 of, by [`pirate_lord_rig`]'s path.
fn shells_of(ticks: &[Vec<Outgoing>]) -> Vec<&AbilityEntityView> {
    let shell = prefab_key("abilities/test/pl_shell");
    let all = ticks.iter().flatten();
    all.filter_map(|out| match &out.event {
        WorldEvent::AbilityEntitySpawned(view) if out.to == SessionId(1) => Some(&**view),
        _ => None,
    })
    .filter(|view| view.prefab == shell)
    .collect()
}

/// The Pirate Lord's passive: a dealt hit's trigger puts a `Basic` spawner on the victim whose
/// f15.f1.f0 is its shell's start velocity (`FUN_14086bfc0`). The shell falls from 5 above,
/// its own contact deals nothing and its blast is its caster's hit.
#[test]
fn moving_place_drops_shell_on_victim() {
    let (mut rig, alice, mob) = pirate_lord_rig();
    let feet = rig.view().sim.at(mob, rig.at(0)).expect("born");
    let mut ticks = Vec::new();
    for ms in (0..=2_000).step_by(40) {
        if [0, 1_000].contains(&ms) {
            ticks.push(rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        }
        ticks.push(rig.tick(ms + 40));
    }
    let all: Vec<&Outgoing> = ticks.iter().flatten().collect();
    let shells = shells_of(&ticks);
    // One shell, 5 above the mob, falling at 15, for both bullets' hits and the blast's.
    let [shell] = shells[..] else {
        panic!("{shells:?}");
    };
    let above = [feet[0], feet[1] + 5.0, feet[2]];
    assert!(
        (0..3).all(|k| near(shell.position[k], above[k])),
        "{shell:?}"
    );
    assert_eq!(shell.velocity, Some([0.0, -15.0, 0.0]));
    assert_eq!(shell.caster, alice);
    // The mob's hits: the two bullets' and the blast's at its class's stat, all alice's.
    let landed: Vec<(EntityId, EntityId, f64)> = all
        .iter()
        .filter(|out| out.to == SessionId(1))
        .filter_map(|out| match &out.event {
            WorldEvent::MobHit {
                mob,
                attacker,
                amount,
                ..
            } => Some((*mob, *attacker, *amount)),
            _ => None,
        })
        .collect();
    let blast = f64::from(PHYSICAL);
    assert_eq!(
        landed,
        [(mob, alice, 1.0), (mob, alice, blast), (mob, alice, 1.0)],
        "{landed:?}"
    );
}

/// The trigger's 30 s cooldown, started at its instant 0x11A's add, lets one shell fall in 30 s.
/// The exe probably removes the 0x11A only at the next world update (`FUN_14092e000`), after the
/// fire's look-up of it (`FUN_1406bf230`). A hit 1 s after the first drops none, and one past 30 s
/// the second.
#[test]
fn second_shell_waits_cooldown() {
    let (mut rig, alice, mob) = pirate_lord_rig();
    let mut ticks = Vec::new();
    for ms in (0..=32_000).step_by(40) {
        if [0, 1_000, 29_000, 31_000].contains(&ms) {
            ticks.push(rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        }
        ticks.push(rig.tick(ms + 40));
    }
    let born: Vec<u64> = shells_of(&ticks)
        .iter()
        .map(|view| view.start.duration_since(rig.at(0)).as_millis() as u64)
        .collect();
    assert_eq!(born.len(), 2, "{born:?}");
    assert!(born[0] < 1_000 && born[1] >= 31_000, "{born:?}");
    let teams = rig.outside(0, |instance, _| {
        [alice, mob].map(|entity| instance.sim.ents.team(entity))
    });
    assert_ne!(teams[0], teams[1]);
    let shells = shells_of(&ticks);
    assert!(
        shells.iter().all(|shell| shell.team == teams[0]),
        "{shells:?}"
    );
}
