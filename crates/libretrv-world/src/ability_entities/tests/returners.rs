//! The returner, 0x22A.

use super::*;

/// The 0x22A turns among `events` to session 1.
fn turns(events: &[Outgoing]) -> Vec<&WorldEvent> {
    let turn = |event: &&WorldEvent| matches!(event, WorldEvent::BulletTurned { .. });
    to(events, 1).into_iter().filter(turn).collect()
}

#[test]
fn returner_explodes_on_owner() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 3.0)],
        vec![
            returner(15.0, hit(100, ""), hit(40, "")),
            blast(BLAST, 0.5, 1),
        ],
    );
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(testmob(), 6.5, 0.5);
    rig.place(2, 60.5, 60.5);
    let shot = rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert!(matches!(
        to(&shot, 2)[..],
        [WorldEvent::BulletFired { returner: Some(spawn), .. }]
            if spawn.pierce == 0 && spawn.turns_on == 0x40F && spawn.start == [0.5, 33.0, 0.5]
    ));
    let bullet = fired(&shot);
    // The tick its impact is born, within 0.5 s, and what the ones up to it told.
    let mut flown = Vec::new();
    let mut caught = 0;
    while born(&flown).is_empty() && caught < 500 {
        caught += 40;
        flown.extend(rig.tick(caught));
    }
    let hits: Vec<&WorldEvent> = to(&flown, 1)
        .into_iter()
        .filter(|event| matches!(event, WorldEvent::MobHit { .. }))
        .collect();
    assert!(
        matches!(hits[..], [WorldEvent::MobHit { mob: hit, amount, .. }]
            if *hit == mob && *amount == 100.0),
        "{hits:?}"
    );
    let told = turns(&flown);
    assert!(
        matches!(told[..], [WorldEvent::BulletTurned { bullet: turned, pierce: -2, from, to }]
            if *turned == bullet && from.flat == 100 && to.flat == 40),
        "{told:?}"
    );
    let told = to(&flown, 1);
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorldEvent::BulletStopped { .. }))
    );
    // Its impact at its owner's body, 0.6 off its axis, and it goes a tick later.
    let [view] = born(&flown)[..] else {
        panic!("{flown:?}");
    };
    assert_eq!(view.prefab, prefab_key(BLAST));
    assert!(
        near(view.position[0], 1.1 + REST_OFFSET) && near(view.position[2], 0.5),
        "{view:?}"
    );
    assert!(gone(&flown).is_empty(), "{flown:?}");
    assert!(
        gone(&rig.tick(caught + 40))
            .iter()
            .any(|(entity, _)| *entity == bullet)
    );
}

#[test]
fn f17_returner_stops_at_block() {
    let prefabs = vec![
        returner(10.0, no_damage(3), no_damage(5)),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![piercer(7.0, 4.2)], prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.mob_at(testmob(), 3.5, 0.5);
    rig.place(2, 60.5, 60.5);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let pierced = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    assert!(matches!(
        to(&pierced, 1)[..],
        [WorldEvent::BulletFired { returner: Some(spawn), .. }] if spawn.pierce == 0x40E
    ));
    // Past the mob with nothing dealt, and no turn until 10 blocks out, 1.43 s on.
    let out = ticks(&mut rig, 40, 1360);
    let dealt = |event: &&&WorldEvent| {
        matches!(
            event,
            WorldEvent::MobHit { .. } | WorldEvent::NothingDealt { .. }
        )
    };
    assert_eq!(to(&out, 1).iter().filter(dealt).count(), 0, "{out:?}");
    assert!(turns(&out).is_empty());
    let turned = ticks(&mut rig, 1400, 1440);
    assert!(
        matches!(turns(&turned)[..], [WorldEvent::BulletTurned { pierce: -2, from, to, .. }]
            if from.block_damage == 3 && to.block_damage == 5),
        "{turned:?}"
    );
    // A wall goes up on its way back: it stops at its face and explodes, wearing it by the hit
    // then in force.
    rig.wall(&[[5, 32, 0], [5, 33, 0]]);
    let back = ticks(&mut rig, 1480, 2400);
    assert!(
        matches!(born(&back)[..], [view] if near(view.position[0], 6.0)),
        "{back:?}"
    );
    let worn = |event: &&&WorldEvent| matches!(event, WorldEvent::BlockDamaged { amount: 5, .. });
    assert_eq!(to(&back, 1).iter().filter(worn).count(), 1, "{back:?}");
    assert!(
        gone(&back)
            .iter()
            .any(|(entity, _)| *entity == fired(&pierced))
    );
}

/// The sweep looks a tick ahead, but its viewers hear of the turn at its time: 16 steps of 1/30 s
/// take it past 15 blocks at 30 blocks a second.
#[test]
fn returner_turn_not_told_early() {
    let prefabs = vec![
        returner(15.0, no_damage(0), no_damage(0)),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 3.0)], prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    rig.fire(alice, [0.5, 33.0, 0.5], [0.0, 0.0, 1.0], 1, 0);
    assert!(turns(&ticks(&mut rig, 40, 520)).is_empty());
    assert_eq!(turns(&rig.tick(560)).len(), 1);
    assert!(turns(&rig.tick(600)).is_empty());
}

#[test]
fn ownerless_returner_flies_out() {
    let prefabs = vec![
        returner(10.0, no_damage(0), no_damage(0)),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![shooter(7.0, 3.0)], prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    let bullet = fired(&rig.fire(alice, [0.5, 33.0, 0.5], [0.0, 0.0, 1.0], 1, 0));
    assert_eq!(turns(&ticks(&mut rig, 40, 1480)).len(), 1);
    // Close enough that a boomerang re-aiming at its owner would reach it.
    rig.place(1, 3.5, 0.5);
    let flown = ticks(&mut rig, 1520, 3080);
    assert!(born(&flown).is_empty(), "{flown:?}");
    assert!(gone(&flown).iter().any(|(entity, _)| *entity == bullet));
}

#[test]
fn returner_turns_at_wall() {
    let prefabs = vec![
        returner(15.0, hit(100, ""), hit(40, "")),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 3.0)], prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    rig.blocks(&[[3, 33, 0]], PLANT);
    rig.wall(&[[6, 33, 0]]);
    let bullet = fired(&rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let flown = ticks(&mut rig, 40, 480);
    assert_eq!(turns(&flown).len(), 1, "{flown:?}");
    assert!(
        matches!(born(&flown)[..], [view] if near(view.position[0], 1.1 + REST_OFFSET)),
        "{flown:?}"
    );
    assert!(gone(&flown).iter().any(|(entity, _)| *entity == bullet));
}
