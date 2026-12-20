//! A swing's reach and the bones it sweeps.

use super::*;

/// A swing reaches as far as its ability's melee volume in the install.
#[test]
fn swing_reach_matches_melee_volume() {
    use libretrv_content::tables::{BlockAttacks, MeleeShape, MeleeVolume};
    let blade = MeleeVolume {
        shape: MeleeShape::Lengthwise {
            radius: 0.2,
            length: 3.25,
        },
        bone: Some("AP_r_prop".to_owned()),
    };
    let wedge = |length| MeleeVolume {
        shape: MeleeShape::Wedge {
            near: 0.5,
            far: 1.4,
            length,
            height: 1.9,
        },
        bone: None,
    };
    let players = crate::world::content::PlayerBuilder::synthetic().with_attacks(
        BlockAttacks::default().with_melee([
            ("abilities/zq/blade", blade),
            ("abilities/zq/lute", wedge(2.0)),
            ("abilities/zq/smash", wedge(4.0)),
        ]),
    );
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 3.8, mob[1], mob[2]]);
    drain(&mut to_alice);
    let now = Instant::now();
    let (east, west) = (std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
    let strike = |f: &mut Fixture, strike: Strike, ability: &[u8], yaw| {
        let strike = f
            .host
            .melee_of(SessionId(1), strike, Some(ability), yaw, now, None);
        f.host
            .strike(&mut f.store, SessionId(1), strike, Some(ability), now)
    };
    let swing = |yaw| Strike::Swing { yaw: Some(yaw) };
    assert_eq!(strike(&mut f, swing(east), b"abilities/zq/none", None), 0);
    assert_eq!(strike(&mut f, swing(east), b"abilities/zq/lute", None), 0);
    assert_eq!(strike(&mut f, swing(west), b"abilities/zq/blade", None), 0);
    assert_eq!(strike(&mut f, swing(east), b"abilities/zq/blade", None), 1);
    // The smash ahead reaches it, behind it does not; without a facing, only what is close.
    assert_eq!(
        strike(&mut f, Strike::Ability, b"abilities/zq/smash", Some(west)),
        0
    );
    assert_eq!(
        strike(&mut f, Strike::Ability, b"abilities/zq/smash", None),
        0
    );
    assert_eq!(
        strike(&mut f, Strike::Ability, b"abilities/zq/smash", Some(east)),
        1
    );
    drain(&mut to_alice);
}

/// A swing with a second bone (0x6C f20) sweeps both passes, one hit a target.
#[test]
fn two_bone_swing_hits_once() {
    use libretrv_content::tables::{
        BlockAttacks, MeleeShape, MeleeVolume, SwingPath, SwingSample, Swings,
    };
    const SPIN: &str = "abilities/zq/spin";
    let capsule = MeleeVolume {
        shape: MeleeShape::Lengthwise {
            radius: 0.2,
            length: 2.45,
        },
        bone: Some("AP_r_prop".to_owned()),
    };
    let (begin, end) = (1.0 / 3.0, 17.0 / 30.0);
    let path = |bone: &str, samples| SwingPath {
        ability: SPIN.to_owned(),
        state: "whirlwind".to_owned(),
        variant: "whirlwind".to_owned(),
        animation: "models/zq@whirlwind.gr2".to_owned(),
        bone: bone.to_owned(),
        duration: 0.8,
        at_attack_speed: false,
        events: vec![(begin, "hit_begin".to_owned()), (end, "hit_end".to_owned())],
        samples,
    };
    let still = |time| SwingSample {
        time,
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    // Half a block out and a block up, turned a full circle through the window.
    let circling = |k: u16| {
        let time = f32::from(k) / 60.0;
        let turn = std::f32::consts::TAU * ((time - begin) / (end - begin)).clamp(0.0, 1.0);
        SwingSample {
            time,
            position: [0.5 * turn.sin(), 1.0, 0.5 * turn.cos()],
            orientation: [0.0, (turn / 2.0).sin(), 0.0, (turn / 2.0).cos()],
        }
    };
    let first = path("AP_r_prop", vec![still(0.0), still(0.8)]);
    let second = path("prop_l_JNT", (0..=48).map(circling).collect());
    let east = std::f32::consts::FRAC_PI_2;
    let struck = |seconds: Vec<SwingPath>| {
        let swings = Swings::from_paths([first.clone()]).with_seconds(seconds);
        let players = crate::world::content::PlayerBuilder::synthetic()
            .with_attacks(BlockAttacks::default().with_melee([(SPIN, capsule.clone())]))
            .with_swings(&swings);
        let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
        let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
        let alice = f.account("Alice");
        let (mut to_alice, _) = f.join(1, alice, 41);
        // Each fae is born 3 blocks east (+x) of Alice; facing east, her left is -z.
        let (c, at) = f
            .host
            .spawn_objects(alice, mob("fae"), 1, ROLE)
            .unwrap()
            .entities[0];
        let born = |f: &mut Fixture, dx: f32, dz: f32| {
            f.moved(1, [at[0] - 3.0 + dx, at[1], at[2] + dz]);
            f.host
                .spawn_objects(alice, mob("fae"), 1, ROLE)
                .unwrap()
                .entities[0]
                .0
        };
        let (a, b) = (born(&mut f, -4.0, 0.0), born(&mut f, -2.0, -2.0));
        f.moved(1, [at[0] - 2.0, at[1], at[2]]);
        drain(&mut to_alice);
        let now = Instant::now();
        let hit = SwingHit {
            variant: 0,
            hit: 0,
            began: now,
            rate: 1.0,
        };
        let swing = Strike::Swing { yaw: Some(east) };
        let strike = (f.host).melee_of(
            SessionId(1),
            swing,
            Some(SPIN.as_bytes()),
            None,
            now,
            Some(hit),
        );
        f.host.strike(
            &mut f.store,
            SessionId(1),
            strike,
            Some(SPIN.as_bytes()),
            now,
        );
        let told: Vec<u64> = drain(&mut to_alice)
            .iter()
            .filter_map(set_health)
            .map(|(id, _)| id)
            .collect();
        [a, b, c].map(|mob| told.iter().filter(|&&id| id == mob).count())
    };
    assert_eq!(struck(vec![second]), [1, 1, 1]);
    assert_eq!(struck(Vec::new()), [0, 0, 1], "f15 alone: today's read");
}

/// A swing on a bone sweeps the variant the client plays.
#[test]
fn bone_swing_sweeps_client_variant() {
    use libretrv_content::tables::{
        BlockAttacks, MeleeShape, MeleeVolume, SwingCycle, SwingPath, SwingSample, Swings,
    };
    let blade = MeleeVolume {
        shape: MeleeShape::Lengthwise {
            radius: 0.2,
            length: 3.25,
        },
        bone: Some("AP_r_prop".to_owned()),
    };
    // The bone a block up, turned so its +z (the blade) points to the attacker's left (+x of
    // its frame), or its right.
    let half = std::f32::consts::FRAC_PI_4;
    let held = |side: f32, time| SwingSample {
        time,
        position: [0.3 * side, 1.0, 0.0],
        orientation: [0.0, side * half.sin(), 0.0, half.cos()],
    };
    let path = |variant: &str, side: f32| SwingPath {
        ability: "abilities/zq/swing".to_owned(),
        state: "melee_swing".to_owned(),
        variant: variant.to_owned(),
        animation: format!("models/zq@{variant}.gr2"),
        bone: "AP_r_prop".to_owned(),
        duration: 0.8,
        at_attack_speed: true,
        events: vec![(0.1, "hit_begin".to_owned()), (0.3, "hit_end".to_owned())],
        samples: (0..=8).map(|k| held(side, k as f32 * 0.1)).collect(),
    };
    let swings = Swings::from_paths([path("melee_swing", 1.0), path("melee_swing_1", -1.0)])
        .with_cycle(
            "abilities/zq/swing",
            SwingCycle {
                start: 0,
                next: vec![1, 0],
                exit_on_end: vec![true, true],
            },
        );
    let attacks = BlockAttacks::default().with_melee([
        ("abilities/zq/swing", blade.clone()),
        ("abilities/zq/arc", blade),
    ]);
    let players = crate::world::content::PlayerBuilder::synthetic()
        .with_attacks(attacks)
        .with_swings(&swings);
    let (_, set) = players.swing_set("abilities/zq/swing").unwrap();
    let [left, right] = [0, 1].map(|k| set.variants[k].sweep.clone().unwrap());
    assert_ne!(left, right);
    assert!(players.swing_set("abilities/zq/arc").is_none());
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with(None, entry, None, FIRST_ID);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mob = fae_beside(&mut f, alice);
    // Facing east (+x), the attacker's left is -z: the fae stands 3 to its left.
    let east = std::f32::consts::FRAC_PI_2;
    f.moved(1, [mob[0], mob[1], mob[2] + 3.0]);
    drain(&mut to_alice);
    let start = Instant::now();
    let melee = |f: &mut Fixture, ability: &[u8], at: Duration| {
        f.host.melee_of(
            SessionId(1),
            Strike::Swing { yaw: Some(east) },
            Some(ability),
            None,
            start + at,
            None,
        )
    };
    let swept = |strike: &Strike| match strike {
        Strike::Melee { reach, .. } => reach.sweep.clone(),
        _ => None,
    };
    let ms = Duration::from_millis;
    // S1's arc misses the fae at its side.
    let arc = melee(&mut f, b"abilities/zq/arc", ms(0));
    assert_eq!(swept(&arc), None);
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            arc,
            Some(b"abilities/zq/arc"),
            start
        ),
        0
    );
    // A held attack: left, right, left, each 0.4 s after the last.
    let first = melee(&mut f, b"abilities/zq/swing", ms(100));
    assert_eq!(swept(&first), Some(left.clone()));
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            first,
            Some(b"abilities/zq/swing"),
            start
        ),
        1
    );
    let second = melee(&mut f, b"abilities/zq/swing", ms(500));
    assert_eq!(swept(&second), Some(right.clone()));
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            second,
            Some(b"abilities/zq/swing"),
            start
        ),
        0
    );
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(900))),
        Some(left.clone())
    );
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(1300))),
        Some(right)
    );
    // A pause past the right swing's 0.8 s: the cycle starts again on the left.
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(2200))),
        Some(left.clone())
    );
    // Another ability between: so does it.
    melee(&mut f, b"abilities/zq/arc", ms(2400));
    assert_eq!(
        swept(&melee(&mut f, b"abilities/zq/swing", ms(2600))),
        Some(left)
    );
    // A held attack's plan: the client's swings at its attack speed (trvd's players' 100: at
    // speed 1). Each variant's hit comes at its window's end. The next swing comes at its
    // end (no `interruptible` here) with the other variant. It starts after the last swing.
    let plan = |f: &mut Fixture, at: Duration| {
        f.host
            .swing_plan(SessionId(1), b"abilities/zq/swing", start + at)
            .unwrap()
    };
    let first = plan(&mut f, ms(2700));
    assert_eq!(first.start, 1, "the left swing at 2.6 s still plays");
    let planned = |after| crate::world::actions::PlannedSwing {
        hits: vec![0.3],
        keys: Vec::new(),
        next_at: 0.8,
        after,
        rate: 1.0,
    };
    assert_eq!(first.variants, [planned(1), planned(0)]);
    assert_eq!(plan(&mut f, ms(4000)).start, 0);
    assert!(
        f.host
            .swing_plan(SessionId(1), b"abilities/zq/arc", start)
            .is_none()
    );
    // A timed hit sweeps its own swing's window, whatever came before.
    let timed = |variant| SwingHit {
        variant,
        hit: 0,
        began: start + ms(5000),
        rate: 1.0,
    };
    let hit = f.host.melee_of(
        SessionId(1),
        Strike::Swing { yaw: Some(east) },
        Some(b"abilities/zq/swing"),
        None,
        start + ms(5300),
        Some(timed(1)),
    );
    assert_eq!(swept(&hit).map(|sweep| sweep.anchors().len()), Some(3));
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(1),
            hit,
            Some(b"abilities/zq/swing"),
            start
        ),
        0,
        "the right swing misses the fae on the left"
    );
    // And the next plan goes on from it.
    assert_eq!(plan(&mut f, ms(5500)).start, 0);
    drain(&mut to_alice);
}
