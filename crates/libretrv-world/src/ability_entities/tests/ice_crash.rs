//! A summon's release (Ice Crash).

use super::*;

const CRASH: &str = "abilities/test/crash";

/// [`CRASH`]: a summon of one [`ICICLE`] at the client's target (f17), released at its end.
fn crash() -> AbilityUse {
    AbilityUse {
        path: prefab_key(CRASH),
        components: vec![SUMMON_USE, 0x146],
        kind: UseKind::Summon(Summon {
            count: 1,
            range: 5.0,
            width: 0.0,
            cost: 0.0,
            weapon: false,
            cooldown: 0.0,
            cast_modifiers: Vec::new(),
            release: 1,
            end_state: String::new(),
            height: 4.5,
            aim_marker: String::new(),
            use_target: true,
            scale: true,
            charges: 1,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(ICICLE),
            stats: vec![1, 7],
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    }
}

/// A rig of [`crash`], whose [`ICICLE`] lands as [`BLAST`], which puts [`CHILL`] on what it hits.
fn crash_rig() -> Rig {
    let mut falling = icicle();
    falling.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(BLAST),
        ..Spawner::default()
    }));
    let chill = blast_with(BLAST, 3.2, 100, CHILL);
    Rig::new(vec![crash()], vec![falling, chill, bare(CHILL, 2.0)])
}

/// Player 1's Ice Crash at `ms`, aimed at `aim` unless `None`: what its end tells.
fn ice_crash(rig: &mut Rig, ms: u64, aim: Option<Aim>) -> Vec<Outgoing> {
    let path = CRASH.to_owned();
    let begin = begin(88, 1, &path);
    rig.input(1, ms, begin);
    if let Some(Aim { direction, target }) = aim {
        let aim = AbilityInput::Aim {
            counter: 1,
            direction,
            target,
        };
        rig.input(1, ms, aim);
    }
    rig.input(1, ms, end(1, &path))
}

#[test]
fn ice_crash_chain_lands_ordered() {
    let aim = |target: [f32; 3]| {
        let direction = [1.0, 0.0, 0.0];
        Some(Aim { direction, target })
    };
    let pillar = vec![[3, 32, 0], [3, 33, 0], [3, 34, 0]];
    // The caster stands at (0.5, 32, 0.5): each aim, the stone set, where the icicle is born.
    let rows = [
        // In range the target keeps its own y; past 5 blocks and within 1 it moves to 5 and to
        // 1, at the caster's y. Then 4.5 up.
        (aim([3.5, 32.5, 0.5]), vec![], [3.5, 37.0, 0.5]),
        (aim([8.5, 32.5, 0.5]), vec![], [5.5, 36.5, 0.5]),
        (aim([1.0, 32.5, 0.5]), vec![], [1.5, 36.5, 0.5]),
        // The target's own cell the bottom of a pillar of 3: stepped up 3, then 4.5.
        (aim([3.5, GROUND, 0.5]), pillar, [3.5, 39.5, 0.5]),
        // A ceiling 2 above: 1 below its face.
        (aim([3.5, GROUND, 0.5]), vec![[3, 34, 0]], [3.5, 33.0, 0.5]),
        // No aim: the caster's x and z.
        (None, vec![], [0.5, 36.5, 0.5]),
    ];
    for (aim, cells, at) in rows {
        let mut rig = crash_rig();
        rig.join(1);
        rig.wall(&cells);
        let released = ice_crash(&mut rig, 0, aim);
        let [view] = born(&released)[..] else {
            panic!("{released:?}");
        };
        let place = view.position;
        assert!(
            (0..3).all(|axis| near(place[axis], at[axis])),
            "{place:?}, not {at:?}"
        );
    }
    // One cast's chain, beside the caster's ally, her stat 1 a made-up 40 (the base array's 0).
    let mut rig = crash_rig();
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[1] = 40.0;
        seed
    });
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = rig.registry.set_ally(SessionId(1), npc, rig.t0).unwrap();
    let ally = ally.unwrap();
    // The caster turned to a made-up yaw, which its icicle faces.
    let (spot, turned) = (Position::new(0.5, GROUND, 0.5), Rotation::new(1.25, 0.0));
    rig.registry
        .move_player(SessionId(1), spot, turned, [0.0; 3])
        .unwrap();
    let mut told = ice_crash(&mut rig, 0, aim([3.5, 32.5, 0.5]));
    let icicle = born(&told)[0].clone();
    let scale = Data::builtin().player_scale();
    let (prefab, mask) = (prefab_key(ICICLE), Some(TERRAIN_MASK));
    assert_eq!(
        (&icicle.prefab, icicle.caster, icicle.parent, icicle.yaw),
        (&prefab, alice, None, Some(1.25))
    );
    assert_eq!((icicle.mask, icicle.scale), (mask, Some(scale)));
    // Its prefab holds no 0x0E: told whole, the client's base array but at its spawner's two
    // stats, which are the caster's (not at the caster's stat 27, say).
    let stats = icicle.stats.unwrap();
    let (sheet, base) = (stats.sheet(), client_base_stats());
    assert_eq!((stats.listed, stats.whole), (vec![1, 7], true));
    assert_eq!([sheet[1], sheet[7]], [stats.values[1], stats.values[7]]);
    assert!(
        (0..STAT_COUNT).all(|stat| matches!(stat, 1 | 7) || sheet[stat] == base[stat]),
        "{sheet:?}"
    );
    // Three mobs about the target, born late enough to sleep through the fall of about 0.65 s.
    for ms in (40..=480).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let spawned = rig
        .registry
        .spawn_mobs(SessionId(1), testmob(), 3, rig.at(480));
    let mobs: Vec<EntityId> = spawned.unwrap().mobs.iter().map(|mob| mob.entity).collect();
    for ms in (520..=800).step_by(40) {
        told.extend(rig.tick(ms));
    }
    // It lands as the explosion and goes; the explosion hits the three in the order they were
    // born, nearest first here, each snared in map f0, and goes a tick later.
    let [_, explosion] = born(&told)[..] else {
        panic!("{told:?}");
    };
    assert_eq!(explosion.prefab, prefab_key(BLAST));
    let mut chain = vec![
        ("born", icicle.entity),
        ("born", explosion.entity),
        ("gone", icicle.entity),
    ];
    chain.extend(mobs.iter().flat_map(|&mob| [("hit", mob), ("snared", mob)]));
    chain.push(("gone", explosion.entity));
    let story: Vec<(&str, EntityId)> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(("born", view.entity)),
            WorldEvent::AbilityEntityGone { entity, .. } => Some(("gone", *entity)),
            WorldEvent::MobHit { mob, .. } => Some(("hit", *mob)),
            WorldEvent::EffectAdded {
                holder,
                map: EffectMap::F0,
                prefab,
                ..
            } if *prefab == prefab_key(CHILL) => Some(("snared", *holder)),
            _ => None,
        })
        .collect();
    assert_eq!(story, chain);
    // The ally within 3.2 of it is named by no event.
    let now = rig.at(800);
    let beside = rig.registry.ally_of(SessionId(1), now).unwrap().position;
    assert!(distance(beside, explosion.position) < 3.2, "{beside:?}");
    let named = format!("{ally:?}");
    assert!(
        !told
            .iter()
            .any(|out| format!("{:?}", out.event).contains(&named)),
        "{told:?}"
    );
}

/// An impact rests 0.001 short of the wall's face (`FUN_140784670`), and a spawner's turn
/// stands the spear up.
#[test]
fn impact_rests_off_face() {
    let mut shot = bullet(0.25, "");
    shot.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(IMPACT),
        ..Spawner::default()
    }));
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![shot, impact(1.0, None)]);
    let alice = rig.join(1);
    rig.wall(&[[5, 33, 0]]);
    let mut told = rig.fire(alice, [0.5, 33.5, 0.5], [1.0, 0.0, 0.0], 1, 0);
    for ms in (40..=320).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let [view] = born(&told)[..] else {
        panic!("{told:?}");
    };
    let [x, y, z] = view.position;
    assert!((x - (5.0 - REST_OFFSET)).abs() < 1e-5 && near(y, 33.5) && near(z, 0.5));
    // The turned Ice Crash.
    let mut turned = crash();
    let turn = [90.0, 0.0, 0.0];
    turned.spawner.as_mut().unwrap().turn = turn;
    let mut falling = icicle();
    falling.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(BLAST),
        turn,
        ..Spawner::default()
    }));
    let mut rig = Rig::new(vec![turned], vec![falling, blast(BLAST, 1.0, 1)]);
    rig.join(1);
    let facing = Rotation::new(30_f32.to_radians(), 0.0);
    rig.registry
        .move_player(
            SessionId(1),
            Position::new(0.5, GROUND, 0.5),
            facing,
            [0.0; 3],
        )
        .unwrap();
    let aim = Aim {
        direction: [1.0, 0.0, 0.0],
        target: [3.5, GROUND, 0.5],
    };
    let mut told = ice_crash(&mut rig, 0, Some(aim));
    for ms in (40..=800).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let [icicle, blasted] = born(&told)[..] else {
        panic!("{told:?}");
    };
    assert_eq!(blasted.prefab, prefab_key(BLAST));
    assert!(
        near(blasted.position[1], GROUND + REST_OFFSET),
        "{blasted:?}"
    );
    for view in [icicle, blasted] {
        let up = rotate(view.rotation().unwrap(), [0.0, 0.0, -6.0]);
        assert!(
            near(up[0], 0.0) && near(up[1], 6.0) && near(up[2], 0.0),
            "{up:?} {view:?}"
        );
    }
}

/// EV33: an impact of a projectile of 0xAE f24 is born turned whole so that its +z faces the
/// contact's normal, its spawner's turn given up. One of f15 takes the projectile's own facing.
/// One of neither keeps the facing and the turn (`FUN_140784670`).
#[test]
fn f24_impact_faces_hit() {
    let turn = [90.0, 0.0, 0.0];
    let shot = |flags: (bool, bool)| {
        let mut shot = bullet(0.25, "");
        shot.spawner = Some(Box::new(Spawner {
            prefab: prefab_key(IMPACT),
            turn,
            ..Spawner::default()
        }));
        if let Some(projectile) = shot.projectile.as_mut() {
            (
                projectile.impact_copies_facing,
                projectile.impact_faces_normal,
            ) = flags;
        }
        shot
    };
    // Each born of a shot along +x into the wall's face at x 5, whose normal is -x.
    let impact_of = |flags| {
        let mut rig = Rig::new(
            vec![shooter(30.0, 1.0)],
            vec![shot(flags), impact(1.0, None)],
        );
        let alice = rig.join(1);
        rig.wall(&[[5, 33, 0]]);
        let mut told = rig.fire(alice, [0.5, 33.5, 0.5], [1.0, 0.0, 0.0], 1, 0);
        for ms in (40..=320).step_by(40) {
            told.extend(rig.tick(ms));
        }
        let [view] = born(&told)[..] else {
            panic!("{told:?}");
        };
        view.clone()
    };
    let ahead = |view: &AbilityEntityView| rotate(view.rotation().unwrap(), [0.0, 0.0, 1.0]);
    let faced = impact_of((false, true));
    let normal = ahead(&faced);
    assert!(
        near(normal[0], -1.0) && near(normal[1], 0.0) && near(normal[2], 0.0),
        "{faced:?}"
    );
    // f15 wins over f24, and neither gives up the spawner's turn.
    let copied = impact_of((true, true));
    assert_eq!(copied.rotation(), spawn_rotation(copied.yaw, [0.0; 3]));
    let kept = impact_of((false, false));
    assert_eq!(kept.whole, None);
    assert_eq!(kept.rotation(), spawn_rotation(kept.yaw, turn));
}
