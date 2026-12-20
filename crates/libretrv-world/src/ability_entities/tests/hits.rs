//! The interactions' hand-off and the target's side (instance/hits.rs), tick order, shields
//! and item casts.

use super::*;

const TYPED_BLAST: &str = "abilities/test/typed_blast";

const SPELL: f32 = 200.0;

#[test]
fn registry_shot_hits_mob() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let begin = begin(77, 1, SHOOTER);
    assert!(rig.input(1, 0, begin).is_empty(), "no other player");
    let shot = AbilityInput::Shot {
        counter: 1,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let fire = rig.input(1, 10, shot);
    // The shot the interaction let through is handed off at once: the bullet, with the draw its
    // Shot took.
    let draw = Prediction::new(alice.0).next_u64();
    assert!(matches!(
        to(&fire, 1)[..],
        [WorldEvent::BulletFired { owner, draw: d, .. }] if *owner == alice && *d == draw
    ));
    // It meets the mob in the steps the tick at 40 ms sweeps, through the target's side every hit
    // takes: the direct form, the shot's kind.
    let hit = rig.tick(40);
    assert!(matches!(
        told_of(&hit, 1, |event| matches!(event, WorldEvent::MobHit { .. }))[..],
        [WorldEvent::MobHit { mob: m, attacker, kind: HitKind::Shot, form: HitForm::Direct, amount, .. }]
            if *m == mob && *attacker == alice && *amount == 100.0
    ));
}

#[test]
fn bullet_type_4_uses_class() {
    for (preferred, taken) in [(1, SPELL), (0, PHYSICAL)] {
        let mut rig = Rig::preferring(
            vec![shooter(30.0, 1.0)],
            vec![projectile(
                BULLET,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                typed(""),
                0.0,
            )],
            Some(preferred),
        );
        let alice = rig.join_seeded(1, |mut seed| {
            seed.base_stats[PHYSICAL_DAMAGE] = PHYSICAL;
            seed.base_stats[SPELL_DAMAGE] = SPELL;
            seed
        });
        let mob = rig.mob(1);
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        // Type 4 resolved before the hit asks whether it deals any damage: all of it is the
        // class's stat.
        let hit = rig.tick(40);
        let taken = f64::from(taken);
        assert_eq!(hits(&to(&hit, 1)), [(mob, taken)], "{preferred}: {hit:?}");
    }
}

#[test]
fn classless_type_4_explosion_does_nothing() {
    let mut rig = Rig::preferring(
        vec![],
        vec![
            explosion(TYPED_BLAST, typed(BLAST_SPAWNER)),
            explosion(BLAST, hit(50, BLAST_SPAWNER)),
            spawner(BLAST_SPAWNER, SMALL_BLAST, &[]),
            blast(SMALL_BLAST, 1.0, 1),
        ],
        Some(1),
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // A mob's explosion of type 4 where alice stands: no class, so nothing at all.
    rig.spawn(EntitySpawn::new(TYPED_BLAST, [0.5, GROUND, 0.5], mob), 0);
    let typed = rig.tick(40);
    assert!(players_hurt(&typed).is_empty(), "{typed:?}");
    assert!(
        told_of(&typed, 1, |event| matches!(
            event,
            WorldEvent::NothingDealt { .. }
        ))
        .is_empty()
    );
    assert!(born(&typed).is_empty());
    assert!(rig.view().effects().on(alice).next().is_none());
    // The same of type 0 hurts her, and its f16 spawns at her.
    rig.spawn(EntitySpawn::new(BLAST, [0.5, GROUND, 0.5], mob), 40);
    let plain = rig.tick(80);
    assert_eq!(players_hurt(&plain), [alice]);
    assert!(matches!(
        born(&plain)[..],
        [view] if view.prefab == prefab_key(SMALL_BLAST) && view.parent == Some(alice)
    ));
}

#[test]
fn dot_tick_makes_effect_spawn() {
    let mut rig = Rig::new(
        vec![],
        vec![
            burn(0.05, hit(10, BLAST_SPAWNER)),
            spawner(BLAST_SPAWNER, SMALL_BLAST, &[]),
            blast(SMALL_BLAST, 1.0, 1),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Its start hit deals nothing and has no effect: nothing spawns at the apply.
    let applied = rig.outside(0, |instance, now| {
        instance.apply_effect((mob, alice, None), BURN, Via::Applier, now)
    });
    assert!(born(&applied).is_empty());
    assert!(born(&rig.tick(40)).is_empty());
    // The tick at 80 lands the grid's point at 50: its hit, then its f16's spawn at the mob.
    let ticked = rig.tick(80);
    let told = to(&ticked, 1);
    let hit = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { mob: m, .. } if *m == mob))
        .unwrap_or_else(|| panic!("{told:?}"));
    let spawned = told
        .iter()
        .position(|event| {
            matches!(event, WorldEvent::AbilityEntitySpawned(view)
                if view.prefab == prefab_key(SMALL_BLAST) && view.parent == Some(mob)
                    && view.caster == alice)
        })
        .unwrap_or_else(|| panic!("{told:?}"));
    assert!(hit < spawned);
    assert_eq!(born(&ticked).len(), 1);
}

#[test]
fn deaths_switch_picks_kill_or_knockout() {
    for deaths in [true, false] {
        let mut rig = Rig::new(
            vec![shooter(30.0, 1.0)],
            vec![projectile(
                BULLET,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                hit(1_000_000_000, ""),
                0.0,
            )],
        );
        // Set on the instance the registry holds, as on each it opens.
        rig.registry.set_player_death(deaths);
        let (alice, bob) = (rig.join(1), rig.join(2));
        rig.pvp();
        rig.place(2, 3.5, 0.5);
        // The first bullet is saved; the second, past its hit window, falls under half, inside
        // 10 s.
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        rig.tick(40);
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 2, 360));
        let hit = rig.tick(400);
        let told = to(&hit, 1);
        assert!(
            told.iter().any(|event| matches!(
                event,
                WorldEvent::PlayerHurt { victim, kind: HitKind::Shot, .. } if *victim == bob
            )),
            "{deaths}: {told:?}"
        );
        let died = told
            .iter()
            .any(|event| matches!(event, WorldEvent::PlayerDied { .. }));
        let knocked = told
            .iter()
            .any(|event| matches!(event, WorldEvent::Knockout { .. }));
        assert_eq!((died, knocked), (deaths, !deaths), "{deaths}");
    }
}

#[test]
fn double_kill_restats_once() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, ""), burn(0.02, hit(100, ""))],
    );
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    // Alice's class is 2 short of level 4, and each mob dies of one hit.
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(3, 118))].into_iter().collect())
    });
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), class)
        .unwrap();
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 2);
    // The burn's first point at 20 ms on the second mob, the bullet on the first's line.
    rig.outside(0, |instance, now| {
        instance.apply_effect((mobs[1], alice, None), BURN, Via::Applier, now)
    });
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let tick = rig.tick(40);
    let told = to(&tick, 1);
    let killed: Vec<EntityId> = told
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobHit {
                mob, died: true, ..
            } => Some(*mob),
            _ => None,
        })
        .collect();
    assert_eq!(
        killed,
        [mobs[1], mobs[0]],
        "the effect's first, then the bullet's"
    );
    let at = |wanted: &dyn Fn(&WorldEvent) -> bool| -> Vec<usize> {
        told.iter()
            .enumerate()
            .filter(|(_, event)| wanted(event))
            .map(|(at, _)| at)
            .collect()
    };
    let gained = at(
        &|event| matches!(event, WorldEvent::ExperienceGained { player, .. } if *player == alice),
    );
    assert_eq!(gained.len(), 2, "{told:?}");
    let restats =
        at(&|event| matches!(event, WorldEvent::StatsChanged { player, .. } if *player == alice));
    assert_eq!(restats.len(), 1, "{told:?}");
    assert!(restats[0] > gained[1]);
}

const DART_SPAWNER: &str = "abilities/test/dart_spawner";

#[test]
fn dot_projectile_hits_at_birth() {
    let mut rig = Rig::new(
        vec![],
        vec![
            burn(0.05, hit(10, DART_SPAWNER)),
            spawner(DART_SPAWNER, DART, &[]),
            projectile(
                DART,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                hit(20, ""),
                0.0,
            ),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    rig.outside(0, |instance, now| {
        instance.apply_effect((mob, alice, None), BURN, Via::Applier, now)
    });
    rig.tick(40);
    // The tick at 80 lands the grid's point at 50: the burn's hit, then its f16's dart, born at
    // the mob after the mobs' part, whose birth sweep meets the mob at once.
    let ticked = rig.tick(80);
    let [dart] = born(&ticked)[..] else {
        panic!("{ticked:?}");
    };
    let dart = dart.entity;
    let told = to(&ticked, 1);
    let burned = first(
        &told,
        |event| matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 10.0),
    );
    let spawned = first(
        &told,
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.entity == dart),
    );
    let darted = first(
        &told,
        |event| matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 20.0),
    );
    assert!(burned < spawned && spawned < darted, "{told:?}");
    // Stopped at its birth, it is gone at the next tick, not in the tick of its birth; so is the
    // dart the point at 100 spawns at the tick at 120.
    assert!(gone(&ticked).is_empty(), "{ticked:?}");
    let next = rig.tick(120);
    assert_eq!(born(&next).len(), 1, "{next:?}");
    assert_eq!(
        gone(&next)
            .into_iter()
            .map(|(entity, _)| entity)
            .collect::<Vec<_>>(),
        [dart]
    );
}

#[test]
fn dot_spawn_follows_mob_tick() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![
            bullet(0.25, ""),
            burn(0.05, hit(10, DART_SPAWNER)),
            spawner(DART_SPAWNER, DART, &[]),
            projectile(
                DART,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                hit(20, ""),
                0.0,
            ),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // A bullet provokes it at the tick at 40 ms; it sets off at the tick at 280 ms, the first it
    // is awake at (tuning.yaml's `ai.wake_ms`).
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    assert_eq!(mobs_hit(&rig.tick(40)), [mob]);
    rig.tick(80);
    rig.outside(200, |instance, now| {
        instance.apply_effect((mob, alice, None), BURN, Via::Applier, now)
    });
    rig.tick(240);
    let ticked = rig.tick(280);
    let [dart] = born(&ticked)[..] else {
        panic!("{ticked:?}");
    };
    let dart = dart.entity;
    let told = to(&ticked, 1);
    let burned = first(
        &told,
        |event| matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 10.0),
    );
    let moved = first(
        &told,
        |event| matches!(event, WorldEvent::MobMoved { mob: m, .. } if *m == mob),
    );
    let spawned = first(
        &told,
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.entity == dart),
    );
    assert!(burned < moved && moved < spawned, "{told:?}");
}

#[test]
fn empty_explosion_tells_only_its_caster() {
    let never = DamageParameters {
        hit: flat_hit(50),
        ..hit(0, OTHER)
    };
    let mut rig = Rig::new(
        vec![],
        vec![
            explosion(BLAST, hit(0, MARK)),
            explosion(SMALL_BLAST, never),
            bare(MARK, 2.0),
            bare(OTHER, 2.0),
        ],
    );
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    let at = [3.5, GROUND, 0.5];
    // Type 0 and nothing in it: the target's side takes nothing, which only alice is told, and
    // the mob is left unprovoked.
    rig.spawn(EntitySpawn::new(BLAST, at, alice), 0);
    let nothing = rig.tick(40);
    let dealt = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
    assert!(mobs_hit(&nothing).is_empty(), "{nothing:?}");
    assert_eq!(
        told_of(&nothing, 1, dealt),
        [&WorldEvent::NothingDealt {
            attacker: alice,
            target: mob
        }]
    );
    assert!(told_of(&nothing, 2, dealt).is_empty());
    // Type -1, 50 in it: never applied, so nothing is told; its f16 goes on all the same.
    rig.spawn(EntitySpawn::new(SMALL_BLAST, at, alice), 40);
    let never = rig.tick(80);
    assert!(mobs_hit(&never).is_empty() && told_of(&never, 1, dealt).is_empty());
    let held: Vec<String> = rig
        .view()
        .effects()
        .on(mob)
        .map(|effect| effect.prefab.clone())
        .collect();
    assert_eq!(held, [prefab_key(MARK), prefab_key(OTHER)]);
}

#[test]
fn mob_shield_hits_reach_shooter() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, ""), blast(BLAST, 3.2, 100), shield()],
    );
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    for (ms, by) in [(0, "a bullet"), (100, "an explosion")] {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((mob, mob, None), SHIELD, Via::Applier, now)
        });
        if ms == 0 {
            fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        } else {
            rig.spawn(EntitySpawn::new(BLAST, [3.5, GROUND, 0.5], alice), ms);
        }
        let hit = rig.tick(ms + 40);
        assert!(mobs_hit(&hit).is_empty(), "{by}: {hit:?}");
        let nothing = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
        assert_eq!(
            told_of(&hit, 1, nothing),
            [&WorldEvent::NothingDealt {
                attacker: alice,
                target: mob
            }],
            "{by}"
        );
        assert!(told_of(&hit, 2, nothing).is_empty(), "{by}");
        // Used up, the shield goes with its removal, every player told.
        for session in [1, 2] {
            assert!(
                to(&hit, session).iter().any(
                    |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == mob)
                ),
                "{by} {session}"
            );
        }
        assert!(rig.view().effects().on(mob).next().is_none(), "{by}");
    }
}

#[test]
fn birth_kill_restats_shooter_after_input() {
    let mut rig = Rig::new(vec![shooter(60.0, 1.0)], vec![bullet(0.25, "")]);
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    // Alice's class is a Novice kill short of level 4 (120), and the mob dies of a hit.
    let xp = &Data::builtin().tuning().xp;
    let kill = xp.slowed(f64::from(xp.kill[0]));
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(3, 120 - kill))].into_iter().collect())
    });
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), class)
        .unwrap();
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 1);
    let begin = begin(77, 1, SHOOTER);
    rig.input(1, 0, begin);
    // At 60 blocks/s the bullet meets the mob 0.0375 s on, in its birth sweep: the Shot's input
    // kills it.
    let shot = AbilityInput::Shot {
        counter: 1,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let input = rig.input(1, 10, shot);
    let told = to(&input, 1);
    let gained = first(&told, |event| {
        *event
            == WorldEvent::ExperienceGained {
                player: alice,
                class,
                amount: kill,
                progress: Progress::at(4, 0),
                levels: 1,
                kills: 1,
            }
    });
    let restat = first(
        &told,
        |event| matches!(event, WorldEvent::StatsChanged { player, .. } if *player == alice),
    );
    assert!(gained < restat, "{told:?}");
    let rank = rig.registry.power_rank(SessionId(1)).unwrap();
    assert_eq!(
        told.last(),
        Some(&&WorldEvent::PowerRankChanged {
            player: alice,
            power_rank: rank
        })
    );
    // The next tick has nothing more to restat.
    let next = rig.tick(40);
    assert!(
        !to(&next, 1).iter().any(|event| matches!(
            event,
            WorldEvent::StatsChanged { .. } | WorldEvent::PowerRankChanged { .. }
        )),
        "{next:?}"
    );
}

#[test]
fn explosion_type_4_uses_class() {
    let mut rig = Rig::preferring(
        vec![],
        vec![ward(), explosion(TYPED_BLAST, typed(MARK)), bare(MARK, 2.0)],
        Some(1),
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Alice's ward casts a type-4 explosion of a factor alone at the mob. Its dealer is none of
    // the instance's players and mobs, so it deals with a mob's neutral stats, its type the spell
    // of alice's class. It is a hit that takes nothing, with no player to tell, and its f16 goes
    // on.
    let alices = born(&rig.spawn(EntitySpawn::new(WARD, [0.5, GROUND, 3.5], alice), 0))[0].entity;
    rig.spawn(EntitySpawn::new(TYPED_BLAST, [3.5, GROUND, 0.5], alices), 0);
    let hit = rig.tick(40);
    assert!(mobs_hit(&hit).is_empty(), "{hit:?}");
    let held: Vec<String> = rig
        .view()
        .effects()
        .on(mob)
        .map(|effect| effect.prefab.clone())
        .collect();
    assert_eq!(held, [prefab_key(MARK)]);
    // The mob's ward casts one at alice: no class at the end of its chain, so nothing at all.
    let mobs = born(&rig.spawn(EntitySpawn::new(WARD, [3.5, GROUND, 3.5], mob), 40))[0].entity;
    rig.spawn(EntitySpawn::new(TYPED_BLAST, [0.5, GROUND, 0.5], mobs), 40);
    let typed = rig.tick(80);
    assert!(players_hurt(&typed).is_empty(), "{typed:?}");
    assert!(rig.view().effects().on(alice).next().is_none());
}

#[test]
fn hits_roll_dice_in_turn() {
    // A double-hit chance between a fresh dice's first two rolls: the first of two hits lands
    // twice and the second once, or the other way round.
    let mut dice = Dice::default();
    let rolls = [dice.unit(), dice.unit()];
    let chance = f32::midpoint(rolls[0], rolls[1]);
    let landings = rolls.map(|roll| if roll <= chance { 2 } else { 1 });
    assert_ne!(landings[0], landings[1]);
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[DOUBLE_HIT_CHANCE] = chance * 1000.0;
        seed
    });
    rig.mob(1);
    let mut landed = Vec::new();
    for ms in [0, 100] {
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        landed.push(mobs_hit(&rig.tick(ms + 40)).len());
    }
    assert_eq!(landed, landings);
}

#[test]
fn self_cast_explosion_is_players() {
    // In a PvP world it hurts bob beside alice and passes alice.
    let mut rig = Rig::new(
        vec![item_burst(BLAST_SPAWNER)],
        vec![spawner(BLAST_SPAWNER, BLAST, &[]), blast(BLAST, 3.2, 100)],
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.pvp();
    rig.place(2, 2.5, 0.5);
    let begun = burst(&mut rig, 1, 0);
    assert!(
        matches!(born(&begun)[..], [view] if view.caster == alice && view.parent == Some(alice)),
        "{begun:?}"
    );
    assert_eq!(players_hurt(&rig.tick(40)), [bob]);
    // Its type-4 hit takes alice's class's type, with her stats.
    let mut rig = Rig::preferring(
        vec![item_burst(BLAST_SPAWNER)],
        vec![
            spawner(BLAST_SPAWNER, TYPED_BLAST, &[]),
            explosion(TYPED_BLAST, typed("")),
        ],
        Some(1),
    );
    rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = PHYSICAL;
        seed.base_stats[SPELL_DAMAGE] = SPELL;
        seed
    });
    let mob = rig.mob(1);
    burst(&mut rig, 1, 0);
    let hit = rig.tick(40);
    let spell = f64::from(SPELL);
    assert_eq!(hits(&to(&hit, 1)), [(mob, spell)], "{hit:?}");
    // Alice's leave takes it, bob told.
    let mut rig = Rig::new(
        vec![item_burst(BLAST_SPAWNER)],
        vec![spawner(BLAST_SPAWNER, BLAST, &[]), blast(BLAST, 3.2, 100)],
    );
    rig.join(1);
    rig.join(2);
    let blast = born(&burst(&mut rig, 1, 0))[0].entity;
    let left = rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert!(
        to(&left.events, 2)
            .iter()
            .any(|event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == blast)),
        "{:?}",
        left.events
    );
}
