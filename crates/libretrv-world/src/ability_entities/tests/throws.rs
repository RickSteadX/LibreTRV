//! Throws and what they leave: bombs, fuses, bodies and spawn lists.

use super::*;

fn bomb_rig(speed: f32, gravity: f32, points: Option<ThrowPoint>) -> Rig {
    let thrower = thrower_of(speed, gravity);
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(BOMB_BLAST);
    }
    let mut boom = blast(BOMB_BLAST, 2.0, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 300;
    }
    Rig::with_content(vec![thrower], vec![bomb, boom], |mut content| {
        content.throw_points = points.into_iter().map(|at| ("knight".into(), at)).collect();
        content
    })
}

/// A stock of five bombs throws five, refuses a sixth, and each stops on the ground.
#[test]
fn bomb_stock_throws_five() {
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(BOMB_BLAST);
    }
    let mut boom = blast(BOMB_BLAST, 2.0, 100);
    boom.explosion.as_mut().unwrap().hit.hit.text = 2;
    let mut rig = Rig::with_content(vec![stock(5)], vec![bomb, boom], |content| content);
    rig.join(1);
    rig.join(2);
    let mob = rig.mob_at(
        MobSeed::new("testmob", Data::builtin(), 100_000.0),
        1.6,
        0.5,
    );
    for counter in 1..=5 {
        let ms = 400 * (counter as u64 - 1);
        let events = throw_whole(&mut rig, ms, counter);
        let (mut left, mut bullet) = (None, None);
        for event in to(&events, 1) {
            match event {
                // The first makes the entry; the others spend a charge of the live one.
                WorldEvent::CooldownStarted { started, .. } if counter == 1 => {
                    left = Some(started.cooldown.charges);
                    assert_eq!(started.cooldown.maximum, 5);
                }
                WorldEvent::CooldownChanged { charges, .. } if counter > 1 => {
                    left = *charges;
                }
                WorldEvent::BulletFired {
                    bullet: id, mask, ..
                } => {
                    assert_eq!(*mask, Some(1));
                    bullet = Some(*id);
                }
                _ => {}
            }
        }
        assert_eq!(left, Some(5 - counter as i32));
        let mut flown = Vec::new();
        for at in (40..=280).step_by(40) {
            flown.extend(rig.tick(ms + at));
        }
        let stopped = gone(&flown).into_iter().find(|(id, _)| Some(*id) == bullet);
        let (_, at) = stopped.expect("it stopped");
        assert!(at[0] > 2.0 && near(at[1], GROUND), "{at:?}");
        let shown = to(&flown, 1).into_iter().find_map(|event| match event {
            WorldEvent::MobHit { mob: hit, text, .. } if *hit == mob => Some(*text),
            _ => None,
        });
        assert_eq!(shown, Some(2));
    }
    let mut sixth = throw_whole(&mut rig, 2_000, 6);
    for ms in (2_040..=3_000).step_by(40) {
        sixth.extend(rig.tick(ms));
    }
    let told = to(&sixth, 1);
    let fired = |event: &&WorldEvent| matches!(event, WorldEvent::BulletFired { .. });
    let refused =
        |event: &&WorldEvent| matches!(event, WorldEvent::InteractionCancelled { counter: 6, .. });
    assert!(!told.iter().any(fired), "{told:?}");
    assert!(told.iter().any(refused), "{told:?}");
}

/// A worn 0x22C under the bar's tag cuts the slot types it names and wraps at the tick.
#[test]
fn cooldown_change_cuts_tagged_slot_types() {
    const GATE: &str = "zq_bar_tag";
    const GATED: &str = "abilities/test/gated";
    let cooled = |name: &str, slot| AbilityUse {
        path: prefab_key(name),
        slot_type: Some(slot),
        ..stock(1)
    };
    let charm = |name: &str, add, slots: &[i64]| {
        let change = CooldownChange {
            add,
            multiply: 1.0,
            slots: slots.to_vec(),
            may_lengthen: false,
            except: Vec::new(),
        };
        let detail = EffectDetail::CooldownChange(change);
        let mut worn = effect(&format!("{name}_effect"), 0x22C, 0.0, &[], detail);
        worn.requirements = Some(Requirements {
            conditions: vec![Condition::Tags(vec![GATE.to_owned()])],
            of_controller: false,
        });
        let item = AbilityUse {
            path: prefab_key(name),
            components: vec![ITEM_EFFECTS_USE],
            kind: UseKind::ItemEffects(ItemEffects {
                effects: vec![worn.path.clone()],
                casts: false,
            }),
            ..AbilityUse::default()
        };
        (item, worn)
    };
    let (a, b, c) = ("abilities/test/a", "abilities/test/b", "abilities/test/c");
    let (two, two_worn) = charm("abilities/test/two", -1.5, &[51, 3]);
    let (far, far_worn) = charm("abilities/test/far", -30.0, &[7]);
    let thrown = AbilityUse {
        slot_type: Some(7),
        ..stock(3)
    };
    let mut uses = vec![cooled(a, 51), cooled(b, 3), cooled(c, 9), thrown, two, far];
    let tags = vec![GATE.to_owned()];
    uses.push(AbilityUse {
        tags,
        ..cooled(GATED, 9)
    });
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.spawner = None;
    let prefabs = vec![bomb, two_worn, far_worn];
    let mut rig = Rig::with_content(uses, prefabs, |content| content);
    let alice = rig.join(1);
    let switched = rig
        .registry
        .switch_cooldowns(SessionId(1), &[a, b, c].map(prefab_key));
    assert_eq!(switched.len(), 3);
    let cuts = |events: &[Outgoing]| -> Vec<(String, f64, Option<i32>)> {
        let told = to(events, 1).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::CooldownChanged {
                path,
                remaining,
                charges,
                ..
            } => Some((path.clone(), *remaining, *charges)),
            _ => None,
        })
        .collect()
    };
    let wear = |rig: &mut Rig, item: u64, name: &str, bar: &[&str]| {
        let worn = vec![(item, prefab_key(name))];
        let bar = bar.iter().map(|path| prefab_key(path)).collect();
        let now = rig.at(0);
        rig.registry.wear(SessionId(1), worn, bar, now)
    };
    assert!(cuts(&wear(&mut rig, 1, "abilities/test/two", &[])).is_empty());
    let events = wear(&mut rig, 2, "abilities/test/two", &[GATED]);
    assert_eq!(
        cuts(&events),
        [(prefab_key(a), 18.5, None), (prefab_key(b), 18.5, None)]
    );
    // The bar's tag is no tag of hers, which a pierce reads.
    assert!(!rig.view().sim.holds_tag(alice, GATE));
    for counter in 1..=2 {
        throw_whole(&mut rig, 0, counter);
    }
    assert!(cuts(&wear(&mut rig, 3, "abilities/test/far", &[GATED])).is_empty());
    let wrap = (prefab_key(THROWER), 20.0, Some(2));
    assert_eq!(cuts(&rig.tick(40)), [wrap]);
}

/// A fuse bomb lands, goes at its period and blows a capsule of cells.
#[test]
fn fuse_rests_where_bomb_hit() {
    const FUSE: &str = "abilities/test/fuse";
    const TIMER: &str = "abilities/test/fuse_trigger";
    const LIT: &str = "abilities/test/fuse_spawn_explosion";
    const CAPSULE: &str = "abilities/test/fuse_explosion";
    let held = |at: usize, class: &str, component: u64, detail: EffectDetail| InlineEffect {
        class: class.to_owned(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{FUSE}#{at}"),
            component,
            -1.0,
            &[],
            detail,
        ))),
    };
    let applies = |effect: &str, by_holder: bool| Applies {
        effect: prefab_key(effect),
        by_holder,
        ..Applies::default()
    };
    let dying = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(applies(LIT, true))
    });
    let timed = EffectDetail::Periodic(Periodic {
        applies: applies(TIMER, false),
        period: 0.5,
        always: true,
        at_once: false,
    });
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1000.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let fuse = Prefab {
        path: prefab_key(FUSE),
        health: Some(-1.0),
        stats: Some(stats),
        lifetime: Some(10.0),
        at_spawn: Some(AtSpawn {
            inline: vec![
                held(0, "combateventeffectspawner", 0x12C, dying),
                held(1, "periodiceffectspawner", 0x13C, timed),
            ],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let mut start = hit(0, "");
    start.hit.health_share = 100.0;
    let (end, tick) = (hit(0, ""), hit(0, ""));
    let interval = 1.0;
    let damage = DamageOverTime {
        start,
        end,
        tick,
        interval,
        ..over_time()
    };
    let timer = effect(
        TIMER,
        0x138,
        0.1,
        &[],
        EffectDetail::Damage(Box::new(damage)),
    );
    let spawn = EffectDetail::Spawn(SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: BASIC_PLACE.into(),
        random: None,
        ring: None,
        prefabs: vec![prefab_key(CAPSULE)],
        stats: Vec::new(),
        field_14: Vec::new(),
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    });
    let lit = effect(LIT, 0x11A, -1.0, &[], spawn);
    let mut capsule = blast(CAPSULE, 1.0, 100);
    if let Some(explosion) = &mut capsule.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 600;
        explosion.offset = [0.0, -1.0, 0.0];
        explosion.shape = Some(MeleeShape::Upright {
            radius: 1.0,
            length: 2.0,
        });
    }
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(FUSE);
    }
    let prefabs = vec![bomb, fuse, timer, lit, capsule];
    let mut rig = Rig::new(vec![thrower_of(10.0, -20.0)], prefabs);
    let alice = rig.join(1);
    rig.wall(&[[2, 29, 0], [4, 31, 0], [0, 31, 0], [2, 33, 0]]);
    let aim = ([1.0, 33.5, 0.5], [4.0, -3.0, 0.0]);
    let thrown = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, THROWER, 7, aim, now), now)
    });
    let mut ticks = vec![(0, thrown)];
    for ms in (40..=1000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let first = |what: &dyn Fn(&WorldEvent) -> bool| {
        let told = |events: &[Outgoing]| to(events, 1).into_iter().any(what);
        ticks
            .iter()
            .find(|(_, events)| told(events))
            .map(|(ms, _)| *ms)
    };
    let view_of = |path: &str| {
        let views = ticks.iter().flat_map(|(_, events)| born(events));
        views
            .into_iter()
            .find(|view| view.prefab == prefab_key(path))
            .unwrap()
            .clone()
    };
    let born_at = |path: &str| {
        let key = prefab_key(path);
        first(
            &|event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == key),
        )
    };
    // It stands where the bomb rests, at its MaxHealth, the thrower's, its inline effects untold.
    let fuse = view_of(FUSE);
    let at = fuse.position;
    assert!(
        near(at[0], 2.411_24) && near(at[1], GROUND + REST_OFFSET),
        "{at:?}"
    );
    assert_eq!(
        (fuse.caster, fuse.health, fuse.effects.len()),
        (alice, Some(1000.0), 0)
    );
    // At the first tick at or past its period a hit of no one ends it, with no creature's state;
    // a tick later its explosion, the thrower's; a tick after that it is gone.
    let died = first(&|event| {
        matches!(event, WorldEvent::MobHit { mob, attacker: EntityId(0), died: true, creature: false, .. }
            if *mob == fuse.entity)
    });
    let died = died.unwrap();
    assert_eq!(born_at(FUSE), Some(died - 520));
    let burst = view_of(CAPSULE);
    assert_eq!(
        (burst.caster, burst.parent, burst.position),
        (alice, Some(fuse.entity), at)
    );
    assert_eq!(born_at(CAPSULE), Some(died + 40));
    let gone = first(
        &|event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == fuse.entity),
    );
    assert_eq!(gone, Some(died + 80));
    // The cells within 1 of the segment from 1 below it to 1 above take the falloff of R 3 from
    // it, no other, though that falloff would reach the last three.
    let worn: BTreeMap<BlockPos, u32> = ticks
        .iter()
        .flat_map(|(_, events)| to(events, 1))
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged {
                pos,
                amount,
                power: 500,
                ..
            } => Some((*pos, *amount)),
            _ => None,
        })
        .collect();
    let amount = |[x, y, z]: [i32; 3]| {
        let d = distance(at, [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5]);
        ((1.0 - (1.0 / 3.0f32) * d) * 600.0) as u32
    };
    for [x, y, z] in [[2, 33, 0], [2, 31, 0], [2, 30, 0], [3, 31, 0], [1, 31, 0]] {
        let taken = worn.get(&BlockPos::new(x, y, z)).copied();
        assert_eq!(taken, Some(amount([x, y, z])), "{x} {y} {z} of {worn:?}");
    }
    for [x, y, z] in [[2, 29, 0], [4, 31, 0], [0, 31, 0]] {
        assert!(amount([x, y, z]) > 0, "{x} {y} {z}");
        assert!(
            !worn.contains_key(&BlockPos::new(x, y, z)),
            "{x} {y} {z} of {worn:?}"
        );
    }
}

/// A fuse on the mob side takes every player's hit within its clamp, and its death is no kill.
#[test]
fn mob_side_fuse_clamps_hits() {
    const IDOL: &str = "abilities/test/idol";
    const FRIEND: &str = "abilities/test/friend_fuse";
    const TIMER: &str = "abilities/test/idol_trigger";
    const LIT: &str = "abilities/test/idol_spawn_explosion";
    const BURST: &str = "abilities/test/idol_explosion";
    const MOB_BLAST: &str = "abilities/test/mob_blast";
    let held = |at: usize, class: &str, component: u64, detail: EffectDetail| InlineEffect {
        class: class.to_owned(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{IDOL}#{at}"),
            component,
            -1.0,
            &[],
            detail,
        ))),
    };
    let applies = |effect: &str, by_holder: bool| Applies {
        effect: prefab_key(effect),
        by_holder,
        ..Applies::default()
    };
    let dying = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(applies(LIT, true))
    });
    let timed = EffectDetail::Periodic(Periodic {
        applies: applies(TIMER, false),
        period: 1.0,
        always: true,
        at_once: false,
    });
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 2.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let idol = Prefab {
        path: prefab_key(IDOL),
        health: Some(-1.0),
        clamp: Some(libretrv_content::tables::HitClamp {
            share: -1.0,
            most: 1,
            least: 0,
        }),
        team: Some(2),
        stats: Some(stats),
        lifetime: Some(20.0),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            aabb: None,
            capsule: Some(BodyCapsule {
                radius: 0.5,
                height: 0.5,
            }),
            parts: Vec::new(),
        }),
        at_spawn: Some(AtSpawn {
            inline: vec![
                held(0, "combateventeffectspawner", 0x12C, dying),
                held(1, "periodiceffectspawner", 0x13C, timed),
            ],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let friend = Prefab {
        path: prefab_key(FRIEND),
        team: Some(1),
        ..idol.clone()
    };
    let mut start = hit(0, "");
    start.hit.health_share = 100.0;
    let damage = DamageOverTime {
        start,
        ..over_time()
    };
    let timer = effect(
        TIMER,
        0x138,
        0.1,
        &[],
        EffectDetail::Damage(Box::new(damage)),
    );
    let lit = effect(
        LIT,
        0x11A,
        -1.0,
        &[],
        EffectDetail::Spawn(SpawnPrefabs {
            place: BASIC_PLACE.into(),
            prefabs: vec![prefab_key(BURST)],
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let mut shot = bullet(0.25, "");
    if let Some(flight) = &mut shot.projectile {
        (flight.hit.hit.fuel_type, flight.hit.hit.fuel_amount) = (1, 1.0);
    }
    let prefabs = vec![
        shot,
        idol,
        friend,
        timer,
        lit,
        blast(BURST, 3.0, 10),
        blast(MOB_BLAST, 2.0, 10),
    ];
    let fuel = libretrv_content::tables::FuelDef {
        max: 6.0,
        mode: libretrv_content::tables::FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = libretrv_content::tables::FuelDefs::from_defs([(1, fuel)]);
    let mut rig = Rig::with_content(vec![shooter(30.0, 1.0)], prefabs, |content| {
        content.with_fuels(fuels)
    });
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 2.5, 4.5);
    rig.place(1, 0.5, 2.5);
    rig.place(2, 0.5, -1.5);
    let ground = |x: f32, z: f32| [x, GROUND, z];
    let mut timeline = Vec::new();
    let mut spawned = Vec::new();
    for (path, x, z) in [
        (IDOL, 0.5, 4.5),
        (IDOL, 0.5, -4.5),
        (IDOL, 6.5, -6.5),
        (FRIEND, -2.5, 2.5),
        // Nearer the mob than either player, out of the first one's blast.
        (IDOL, 4.5, 5.5),
    ] {
        let events = rig.spawn(EntitySpawn::new(path, ground(x, z), alice), 0);
        spawned.push(born(&events)[0].clone());
        timeline.push((0, events));
    }
    let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|k| spawned[k].entity);
    // Each shows its prefab's team, the mob side's 2 and the team-1 fuse's 1.
    let teams: Vec<i64> = spawned.iter().map(|view| view.team).collect();
    assert_eq!(teams, [2, 2, 2, 1, 2]);
    let up = |x: f32, z: f32| [x, GROUND + 0.5, z];
    timeline.push((0, rig.fire(alice, up(0.5, 3.0), [0.0, 0.0, 1.0], 1, 0)));
    timeline.push((0, rig.fire(alice, up(0.0, 2.5), [-1.0, 0.0, 0.0], 2, 0)));
    timeline.push((0, rig.fire(bob, up(0.5, -2.0), [0.0, 0.0, -1.0], 1, 0)));
    // Bob stands by the first idol for its blast.
    rig.place(2, -0.5, 4.5);
    timeline.push((40, rig.tick(40)));
    timeline.push((80, rig.fire(alice, up(0.5, 3.0), [0.0, 0.0, 1.0], 3, 80)));
    for ms in (120..=160).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let over_b = EntitySpawn::new(MOB_BLAST, ground(0.5, -4.5), mob);
    timeline.push((200, rig.spawn(over_b, 200)));
    for ms in (240..=2200).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let told = |ms: u64| {
        let events = timeline.iter().filter(move |(at, _)| *at == ms);
        events.flat_map(|(_, events)| to(events, 1))
    };
    let hits_on = |fuse: EntityId| -> Vec<(u64, EntityId, f64, bool)> {
        let all = timeline
            .iter()
            .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |event| (*ms, event)));
        all.filter_map(|(ms, event)| match event {
            WorldEvent::MobHit {
                mob,
                attacker,
                health_after,
                died,
                creature: false,
                ..
            } if *mob == fuse => Some((ms, *attacker, *health_after, *died)),
            _ => None,
        })
        .collect()
    };
    // The thrower's bullets take 1 of its 2 each, and at the second it dies, no creature; the
    // other player's takes 1; the mob's blast takes nothing, and the timer the last.
    assert_eq!(hits_on(a), [(0, alice, 1.0, false), (80, alice, 0.0, true)]);
    assert_eq!(
        hits_on(b),
        [(40, bob, 1.0, false), (1000, NO_CASTER, 0.0, true)]
    );
    // Left alone, its timer takes 1 a period: it goes at its second, not its first.
    assert_eq!(
        hits_on(c),
        [(1000, NO_CASTER, 1.0, false), (2000, NO_CASTER, 0.0, true)]
    );
    assert_eq!(hits_on(e), hits_on(c));
    // A team-1 fuse lets the bullet by and goes at its timer's first period.
    assert_eq!(hits_on(d), [(1000, NO_CASTER, 0.0, true)]);
    // Each landing filled its shooter's fuel.
    let fuel_of = |who: EntityId| -> Vec<(u64, f32)> {
        let all = timeline
            .iter()
            .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |event| (*ms, event)));
        all.filter_map(|(ms, event)| match event {
            WorldEvent::FuelChanged {
                entity,
                kind: 1,
                new,
                ..
            } if *entity == who => Some((ms, *new)),
            _ => None,
        })
        .collect()
    };
    assert_eq!(fuel_of(alice), [(0, 1.0), (80, 2.0)]);
    assert_eq!(fuel_of(bob), [(40, 1.0)]);
    // A tick after its death its explosion, the thrower's, hits the mob and neither player.
    let burst = timeline.iter().flat_map(|(_, events)| born(events));
    let burst: Vec<_> = burst
        .filter(|view| view.prefab == prefab_key(BURST))
        .collect();
    let first = burst.first().expect("no explosion");
    assert_eq!((first.caster, first.parent), (alice, Some(a)));
    let blasted: Vec<&WorldEvent> = told(160).collect();
    assert!(
        blasted
            .iter()
            .any(|event| matches!(event, WorldEvent::MobHit { mob: hit, .. } if *hit == mob)),
        "{blasted:?}"
    );
    let all: Vec<&WorldEvent> = (timeline.iter())
        .flat_map(|(_, events)| to(events, 1))
        .collect();
    let hurt = |event: &&WorldEvent| match event {
        WorldEvent::PlayerHurt { attacker, .. } => *attacker != mob,
        _ => false,
    };
    assert!(!all.iter().any(hurt), "{all:?}");
    // The mob passes the idol beside it: it swings at the players alone.
    let swings: Vec<EntityId> = (all.iter())
        .filter_map(|event| match event {
            WorldEvent::MobAttack {
                mob: by, target, ..
            } if *by == mob => Some(*target),
            _ => None,
        })
        .collect();
    assert!(!swings.is_empty(), "{all:?}");
    assert!(
        swings.iter().all(|target| [alice, bob].contains(target)),
        "{swings:?}"
    );
    // No death of a fuse gives experience.
    let xp = |event: &&WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    assert!(!all.iter().any(xp));
}

/// A fuse and minion bound to their owner's class go quietly after a switch away or a death.
#[test]
fn player_spawns_go_quietly_with_owner() {
    use libretrv_content::tables::OwnerCheck;
    const FUSE: &str = "abilities/test/classed_fuse";
    const OTHER: &str = "abilities/test/other_fuse";
    const KEPT: &str = "abilities/test/kept_fuse";
    const MINION: &str = "abilities/test/classed_minion";
    const OTHER_MINION: &str = "abilities/test/other_minion";
    const TIMER: &str = "abilities/test/fuse_timer";
    const LIT: &str = "abilities/test/fuse_lit";
    const BURST: &str = "abilities/test/fuse_burst";
    let (knight, mage) = (3, 7);
    let check = |class: Option<i64>| {
        Some(OwnerCheck {
            range: 0.0,
            class,
            with_owner: true,
        })
    };
    let held = |path: &str, at: usize, class: &str, component: u64, detail| InlineEffect {
        class: class.to_owned(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{path}#{at}"),
            component,
            -1.0,
            &[],
            detail,
        ))),
    };
    let applies = |effect: &str, by_holder| Applies {
        effect: prefab_key(effect),
        by_holder,
        ..Applies::default()
    };
    let fuse = |path: &str, class: Option<i64>| {
        let dying = EffectDetail::Trigger(Trigger {
            on_death: true,
            ..hearing(applies(LIT, true))
        });
        let timed = EffectDetail::Periodic(Periodic {
            applies: applies(TIMER, false),
            period: 10.0,
            always: true,
            at_once: false,
        });
        let mut stats = vec![0.0; STAT_COUNT];
        stats[2] = 2.0;
        Prefab {
            path: prefab_key(path),
            health: Some(-1.0),
            team: Some(1),
            stats: Some(stats),
            lifetime: Some(20.0),
            owner_check: check(class),
            at_spawn: Some(AtSpawn {
                inline: vec![
                    held(path, 0, "combateventeffectspawner", 0x12C, dying),
                    held(path, 1, "periodiceffectspawner", 0x13C, timed),
                ],
                effects: Vec::new(),
            }),
            ..Prefab::default()
        }
    };
    let minion = |path: &str, class| Prefab {
        path: prefab_key(path),
        lifetime: Some(20.0),
        owner_check: check(Some(class)),
        ..chicken()
    };
    let lit = effect(
        LIT,
        0x11A,
        -1.0,
        &[],
        EffectDetail::Spawn(SpawnPrefabs {
            place: BASIC_PLACE.into(),
            prefabs: vec![prefab_key(BURST)],
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let prefabs = vec![
        fuse(FUSE, Some(knight)),
        fuse(OTHER, Some(mage)),
        fuse(KEPT, None),
        minion(MINION, knight),
        minion(OTHER_MINION, mage),
        bare(TIMER, 1.0),
        lit,
        blast(BURST, 3.0, 10),
    ];
    let class = |id: &str| ClassInfo {
        id: id.into(),
        display_key: None,
        display_name: None,
        is_variant: false,
    };
    let classes = ClassCatalog::from_classes(&[class("knight"), class("mage")]).unwrap();
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        content.classes = classes;
        content
    });
    let ids: Vec<crate::ClassId> = rig
        .registry
        .content()
        .classes
        .iter()
        .map(|c| c.id)
        .collect();
    rig.registry
        .set_class_blocks(ids.iter().copied().zip([3, 7]).collect());
    let alice = rig.join(1);
    let at = [0.5, GROUND, 4.5];
    let mut timeline = Vec::new();
    let spawn = |rig: &mut Rig, timeline: &mut Vec<_>, path: &str, ms| {
        let events = rig.spawn(EntitySpawn::new(path, at, alice), ms);
        let fuse = born(&events).first().map(|view| view.entity);
        let entity = fuse.or(sown(&events).first().map(|view| view.entity));
        timeline.push((ms, events));
        entity
    };
    let fuse = spawn(&mut rig, &mut timeline, FUSE, 0);
    let kept = spawn(&mut rig, &mut timeline, KEPT, 0);
    let mine = spawn(&mut rig, &mut timeline, MINION, 0);
    for ms in (40..=80).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), ids[1])
        .unwrap();
    for ms in (120..=160).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    // After the switch the knight's are refused at their birth, the mage's born.
    let refused = spawn(&mut rig, &mut timeline, FUSE, 180);
    let other = spawn(&mut rig, &mut timeline, OTHER, 180);
    let theirs = spawn(&mut rig, &mut timeline, OTHER_MINION, 180);
    for ms in (200..=280).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    // Two spikes past the hit window: the first saved, the second a death.
    for ms in [300, 700] {
        let spiked = rig.outside(ms, |instance, now| instance.sim.spiked(alice, 100.0, now));
        timeline.push((ms, spiked));
    }
    for ms in (720..=1200).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let all = || {
        timeline
            .iter()
            .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |e| (*ms, e)))
    };
    let died =
        all().find(|(_, e)| matches!(e, WorldEvent::PlayerDied { victim, .. } if *victim == alice));
    assert_eq!(died.map(|(ms, _)| ms), Some(700));
    assert_eq!(refused, None);
    let gone: Vec<(u64, EntityId)> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntityGone { entity, .. } => Some((ms, *entity)),
            _ => None,
        })
        .collect();
    let [fuse, mine, other, theirs] = [fuse, mine, other, theirs].map(Option::unwrap);
    assert_eq!(
        gone,
        [(120, fuse), (120, mine), (720, other), (720, theirs)]
    );
    assert!(kept.is_some());
    // Removals, not deaths: no hit kills them, no explosion is born, no kill is credited.
    let quiet = |event: &WorldEvent| match event {
        WorldEvent::MobHit { died, .. } => *died,
        WorldEvent::AbilityEntitySpawned(view) => view.prefab == prefab_key(BURST),
        WorldEvent::ExperienceGained { .. } => true,
        _ => false,
    };
    assert!(!all().any(|(_, event)| quiet(event)));
}

/// A body at `path` tagged `tags`: health 1 and no brain, an inline 0x12C applying `dying` at its
/// death, and a 30 s life.
fn body_of(path: &str, dying: &str, tags: &[&str]) -> Prefab {
    let trigger = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(by_holder(dying))
    });
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let death = effect(&format!("{path}#0"), 0x12C, -1.0, &[], trigger);
    Prefab {
        path: prefab_key(path),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        health: Some(-1.0),
        stats: Some(stats),
        lifetime: Some(30.0),
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "combateventeffectspawner".to_owned(),
                effects: Vec::new(),
                prefab: Some(Box::new(death)),
            }],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    }
}

/// A body stands with its health, a mob's blast passing it, and dies of a drain alone.
#[test]
fn body_dies_only_to_drain() {
    const BODY: &str = "abilities/test/crystal";
    const LIT: &str = "abilities/test/crystal_spawn_explosion";
    const BURST: &str = "abilities/test/crystal_explosion";
    const POP: &str = "abilities/test/crystal_pop";
    const MOB_BLAST: &str = "abilities/test/mob_blast";
    let body = body_of(BODY, LIT, &[]);
    let lit = effect(
        LIT,
        0x11A,
        -1.0,
        &[],
        EffectDetail::Spawn(SpawnPrefabs {
            place: BASIC_PLACE.into(),
            prefabs: vec![prefab_key(BURST)],
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let drain = Drain {
        period: 1.0,
        health_share: 1.0,
        ..Drain::default()
    };
    let pop = effect(POP, 0x25E, 0.1, &[], EffectDetail::Drain(drain));
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(BODY);
    }
    let prefabs = vec![
        bomb,
        body,
        lit,
        pop,
        blast(BURST, 3.0, 10),
        blast(MOB_BLAST, 2.0, 10),
    ];
    let mut rig = Rig::new(vec![thrower_of(10.0, -20.0)], prefabs);
    let alice = rig.join(1);
    let mob = rig.mobs(1, standing_mob(), 1)[0];
    rig.wall(&[[2, 29, 0], [4, 31, 0], [0, 31, 0], [2, 33, 0]]);
    let aim = ([1.0, 33.5, 0.5], [4.0, -3.0, 0.0]);
    let thrown = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, THROWER, 7, aim, now), now)
    });
    let left = rig.spawn(EntitySpawn::new(BODY, [6.5, GROUND, 6.5], alice), 0);
    let left = born(&left)[0].entity;
    let mut timeline = vec![(0, thrown)];
    for ms in (40..=160).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    // It stands where the bomb rests, at its MaxHealth.
    let view = timeline.iter().flat_map(|(_, events)| born(events));
    let view = view.into_iter().find(|v| v.prefab == prefab_key(BODY));
    let crystal = view.expect("no body").clone();
    assert!(near(crystal.position[0], 2.411_24), "{crystal:?}");
    assert_eq!((crystal.caster, crystal.health), (alice, Some(1.0)));
    let over = EntitySpawn::new(MOB_BLAST, crystal.position, mob);
    timeline.push((200, rig.spawn(over, 200)));
    for ms in (240..=360).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let popped = rig.outside(400, |instance, now| {
        instance.apply_effect((crystal.entity, NO_CASTER, None), POP, Via::Applier, now)
    });
    timeline.push((400, popped));
    for ms in (440..=560).step_by(40).chain([29_960, 30_040, 30_080]) {
        timeline.push((ms, rig.tick(ms)));
    }
    let all = || {
        (timeline.iter()).flat_map(|(ms, events)| to(events, 1).into_iter().map(move |e| (*ms, e)))
    };
    let hits: Vec<(u64, EntityId, EntityId, bool, bool)> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::MobHit {
                mob: hit,
                attacker,
                died,
                creature,
                ..
            } if [crystal.entity, left].contains(hit) => {
                Some((ms, *hit, *attacker, *died, *creature))
            }
            _ => None,
        })
        .collect();
    assert_eq!(hits, [(400, crystal.entity, NO_CASTER, true, false)]);
    let bursts: Vec<(u64, EntityId, Option<EntityId>, [f32; 3])> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntitySpawned(v) if v.prefab == prefab_key(BURST) => {
                Some((ms, v.caster, v.parent, v.position))
            }
            _ => None,
        })
        .collect();
    let burst = (440, alice, Some(crystal.entity), crystal.position);
    assert_eq!(bursts, [burst]);
    let gone: Vec<(u64, EntityId)> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntityGone { entity, .. } => Some((ms, *entity)),
            _ => None,
        })
        .filter(|(_, entity)| [crystal.entity, left].contains(entity))
        .collect();
    assert_eq!(gone, [(480, crystal.entity), (30_040, left)]);
}

/// A finder of type 39 finds its caster's own body, whose aura casts as its owner.
#[test]
fn type_39_finder_finds_casters_body() {
    use libretrv_content::tables::{CHUNK_ENTITY, HAS_TAG, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/bd5_{name}"));
    let pulse = |effect: &str, period| Pulse {
        applies: Applies {
            effect: path(effect),
            by_holder: true,
            ..Applies::default()
        },
        period,
        ..still_pulse()
    };
    let bodies = |types: Vec<i64>| Finder {
        types,
        filter: Filter::Class {
            name: HAS_TAG.to_owned(),
            tag: "t".to_owned(),
            owner: TagOwner::Searcher,
        },
        ..finder_of(-1, 25.0, &[], NONE)
    };
    let found = |name: &str, duration, applies, period, finder| Prefab {
        finder: Some(finder),
        ..effect(
            &path(name),
            0x108,
            duration,
            &[],
            EffectDetail::Pulse(pulse(applies, period)),
        )
    };
    let prefabs = vec![
        found(
            "find",
            0.1,
            "aura",
            100.0,
            Box::new(bodies(vec![CHUNK_ENTITY])),
        ),
        found("find_44", 0.1, "aura", 100.0, Box::new(bodies(vec![44]))),
        found(
            "aura",
            2.0,
            "buff",
            1.0,
            Box::new(finder_of(-1, 5.0, &[FRIENDLY], NONE)),
        ),
        refreshable(bare(&path("buff"), 30.0)),
        body_of(&path("body"), &path("dying"), &["t"]),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let [alice, bob, carol, dave] = [1, 2, 3, 4].map(|session| rig.join(session));
    for (session, x) in [(1, 0.5), (2, 8.5), (3, 2.5), (4, -10.5)] {
        rig.place(session, x, 0.5);
    }
    let mut body = |owner, x| {
        let events = rig.spawn(
            EntitySpawn::new(&path("body"), [x, GROUND, 0.5], owner),
            100,
        );
        born(&events)[0].entity
    };
    body(alice, 4.5);
    body(dave, -6.5);
    let mut events = Vec::new();
    for (ms, name) in [(200, "find_44"), (280, "aura"), (360, "find")] {
        let applied = rig.outside(ms, |instance, now| {
            let ask = (alice, alice, None);
            instance.sim.apply(ask, &path(name), Via::Applier, now)
        });
        events.push((ms, applied.events));
        events.push((ms + 40, rig.tick(ms + 40)));
    }
    for ms in (440..=2_400).step_by(40) {
        events.push((ms, rig.tick(ms)));
    }
    let buff = path("buff");
    let told = (events.iter()).flat_map(|(ms, events)| to(events, 1).into_iter().map(|e| (*ms, e)));
    let (mut added, mut buffs) = (Vec::new(), BTreeMap::new());
    let mut refreshed = BTreeSet::new();
    for (ms, event) in told {
        match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                caster,
                ..
            } if *prefab == buff => {
                added.push((ms, *holder, *caster));
                buffs.insert(*effect, *holder);
            }
            WorldEvent::EffectRefreshed { effect, .. } => {
                refreshed.extend(buffs.get(effect).copied());
            }
            _ => {}
        }
    }
    // Carol of Alice's own aura; then Alice and Bob of b's, Carol's copy refreshed; never Dave.
    let want = [(280, carol, alice), (360, alice, alice), (360, bob, alice)];
    assert_eq!(added, want);
    assert!(
        refreshed.contains(&carol) && !refreshed.contains(&dave),
        "{refreshed:?}"
    );
}

/// An inline spawn list of `effects` at `index` of `holder`, read as the 0x5C it is: `held`
/// ends its children with it, `to_owner` puts them on its holder's owner.
fn spawn_list(
    holder: &str,
    index: usize,
    effects: &[&str],
    held: bool,
    to_owner: bool,
) -> InlineEffect {
    let effects: Vec<String> = effects.iter().map(|path| prefab_key(path)).collect();
    let list = EffectDetail::Apply(ApplyEffects {
        effects: effects.clone(),
        held,
        ends_children: held,
        to_owner,
        ..ApplyEffects::default()
    });
    let path = format!("{holder}#{index}");
    InlineEffect {
        class: "spawneffectseffect".to_owned(),
        effects,
        prefab: Some(Box::new(effect(&path, 0x5C, -1.0, &[], list))),
    }
}

/// An inline spawn list lands as its flags say, and its child's end elsewhere is told.
#[test]
fn inline_spawns_land_by_flags() {
    let path = |name: &str| prefab_key(&format!("abilities/test/bd6_{name}"));
    let (body, swap, mark) = (path("body"), path("swap"), path("mark"));
    let mut crystal = body_of(&body, &path("dying"), &[]);
    if let Some(at_spawn) = &mut crystal.at_spawn {
        at_spawn
            .inline
            .push(spawn_list(&body, 1, &[&swap], true, true));
    }
    let pair = Swap {
        from: prefab_key("abilities/test/bd6_throw"),
        to: prefab_key("abilities/test/bd6_pop"),
    };
    let swapping = EffectDetail::Swap(vec![pair.clone()]);
    let at_spawn = AtSpawn {
        inline: vec![spawn_list(IMPACT, 0, &[&mark, BLAST_SPAWNER], false, false)],
        effects: Vec::new(),
    };
    let prefabs = vec![
        crystal,
        effect(&swap, SWAP_COMPONENT, -1.0, &[], swapping),
        impact(0.2, Some(at_spawn)),
        bare(&mark, 5.0),
        spawner(BLAST_SPAWNER, BLAST, &[]),
        blast(BLAST, 3.2, 100),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let birth = rig.spawn(EntitySpawn::new(&body, [4.5, GROUND, 0.5], alice), 0);
    let [b] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    assert!(b.effects.is_empty(), "{b:?}");
    let added = adds(&to(&birth, 1));
    assert_eq!(added, [(alice, swap.as_str())]);
    assert_eq!(rig.registry.swaps(SessionId(1)), [pair]);
    let b = b.entity;
    let mut removed = Vec::new();
    for ms in (40..=29_960).step_by(29_920).chain([30_040, 30_080]) {
        let events = rig.tick(ms);
        removed.extend(to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::EffectRemoved { holder, .. } => Some((ms, *holder)),
            WorldEvent::AbilityEntityGone { entity, .. } if *entity == b => Some((ms, b)),
            _ => None,
        }));
    }
    assert_eq!(removed, [(30_040, alice), (30_040, b)]);
    assert!(rig.registry.swaps(SessionId(1)).is_empty());
    // A one-shot list on the impact's holder lands once, cast by the thrower, and the blast it
    // spawns hits as hers.
    rig.join(2);
    let mob = rig.mob_at(still_mob(), 0.5, 5.5);
    let birth = rig.spawn(EntitySpawn::new(IMPACT, [0.5, GROUND, 3.5], alice), 30_100);
    let [entity, _blast] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    let held: Vec<(&str, EntityId, EntityId)> = (entity.effects.iter())
        .map(|held| (held.prefab.as_str(), held.caster, held.from))
        .collect();
    assert_eq!(held, [(mark.as_str(), alice, entity.entity)]);
    let after = rig.tick(30_140);
    let hits: Vec<(EntityId, EntityId)> = (to(&birth, 1).into_iter().chain(to(&after, 1)))
        .filter_map(|event| match event {
            WorldEvent::MobHit { mob, attacker, .. } => Some((*mob, *attacker)),
            _ => None,
        })
        .collect();
    assert_eq!(hits, [(mob, alice)]);
}

/// A forward capsule and its offset turn with the explosion.
#[test]
fn explosion_capsule_turns_with_yaw() {
    let mut boom = blast(BLAST, 0.5, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 600;
        explosion.offset = [0.0, 0.0, 1.0];
        explosion.shape = Some(MeleeShape::Lengthwise {
            radius: 0.5,
            length: 4.0,
        });
    }
    let mut rig = Rig::new(vec![], vec![boom]);
    let alice = rig.join(1);
    rig.wall(&[[2, 40, 0], [3, 40, 0], [0, 40, 0], [1, 40, 2]]);
    // Facing +x, the segment runs from x 2.5 on: R 3 reaches the first two; behind it, or off to
    // its side where an unturned one would lie, nothing is taken.
    let mut spawn = EntitySpawn::new(BLAST, [1.5, 40.5, 0.5], alice);
    spawn.yaw = Some(std::f32::consts::FRAC_PI_2);
    rig.spawn(spawn, 40);
    let told = rig.tick(80);
    let worn: BTreeMap<BlockPos, u32> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged {
                pos,
                amount,
                power: 500,
                ..
            } => Some((*pos, *amount)),
            _ => None,
        })
        .collect();
    let falloff = |d: f32| ((1.0 - (1.0 / 3.0f32) * d) * 600.0) as u32;
    assert_eq!(
        worn,
        BTreeMap::from([
            (BlockPos::new(2, 40, 0), falloff(1.0)),
            (BlockPos::new(3, 40, 0), falloff(2.0)),
        ])
    );
}

/// An explosion meets its targets about its position plus its offset, turned with it.
#[test]
fn explosion_offset_moves_targets() {
    let mut boom = blast(BLAST, 1.0, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.offset = [0.0, 0.0, 4.0];
    }
    let mut rig = Rig::new(vec![], vec![boom]);
    let alice = rig.join(1);
    rig.join(2);
    let seed = MobSeed::new("testmob", Data::builtin(), 1000.0);
    // At its position, where the unturned offset lies, and where the turned one does.
    let [_, _, ahead] =
        [(1.5, 0.5), (1.5, 4.5), (5.5, 0.5)].map(|(x, z)| rig.mob_at(seed.clone(), x, z));
    let mut spawn = EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice);
    spawn.yaw = Some(std::f32::consts::FRAC_PI_2);
    rig.spawn(spawn, 40);
    assert_eq!(mobs_hit(&rig.tick(80)), [ahead]);
}

#[test]
fn throw_flies_lifted_aim() {
    let mut rig = bomb_rig(10.0, -20.0, None);
    let alice = rig.join(1);
    // Aimed 36.87 degrees down along +x; a throw leaves the class's bone, not the origin sent.
    let aim = [4.0, -3.0, 0.0];
    let mut events = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, THROWER, 7, ([1.0, 33.5, 0.5], aim), now), now)
    });
    let told = to(&events, 1);
    let [
        WorldEvent::BulletFired {
            owner,
            draw: 7,
            prefab,
            origin,
            velocity,
            ..
        },
    ] = told[..]
    else {
        panic!("{told:?}");
    };
    let velocity = *velocity;
    // From the default bone 0.5 up and 0.75 ahead at f1, its pitch the aim's + atan 0.4 and its
    // yaw the aim's.
    let pitch = |way: [f32; 3]| way[1].atan2(way[0].hypot(way[2])).to_degrees();
    assert_eq!(
        (*owner, prefab.as_str(), *origin),
        (alice, prefab_key(BOMB).as_str(), [1.25, GROUND + 0.5, 0.5])
    );
    assert!(
        near(distance([0.0; 3], velocity), 10.0) && velocity[2] == 0.0,
        "{velocity:?}"
    );
    assert!(
        near(pitch(velocity) - pitch(aim), 21.801_41),
        "{velocity:?}"
    );
    // f2's -20 brings it onto the ground's top 0.1203 s on, at x 2.411; its prefab's 0 would take
    // it on to x 3.11. It explodes there, and at the next tick the blast wears the cell below.
    for ms in (40..=280).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let blasts: Vec<[f32; 3]> = born(&events)
        .iter()
        .filter(|view| view.prefab == prefab_key(BOMB_BLAST))
        .map(|view| view.position)
        .collect();
    let [at] = blasts[..] else {
        panic!("{events:?}");
    };
    assert!(
        near(at[0], 2.411_24) && near(at[1], GROUND) && at[2] == 0.5,
        "{at:?}"
    );
    let below = BlockPos::new(2, 31, 0);
    let worn = to(&events, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::BlockDamaged { pos, power: 500, hitter, .. }
            if *pos == below && *hitter == alice)
    });
    assert!(worn, "{events:?}");
}

#[test]
fn throw_turns_bone_to_aim() {
    // A bomb's f1 36 and f2 -46; the default bone (0, 1.0, 1.5) at the player's 0.5.
    let mut rig = bomb_rig(36.0, -46.0, None);
    rig.join(1);
    // The player moves to `feet` at `velocity` at `moved` ms and throws along `aim` at `thrown`.
    let throw = |rig: &mut Rig, (feet, velocity): ([f32; 3], [f32; 3]), aim, (moved, thrown)| {
        let ([x, y, z], session, facing) = (feet, SessionId(1), Rotation::default());
        let (spot, at, registry) = (Position::new(x, y, z), rig.at(moved), &mut rig.registry);
        let moved = registry.move_player_at(session, spot, facing, velocity, at);
        moved.unwrap();
        let owner = rig.registry.player(session).unwrap().entity;
        let fire = |instance: &mut Instance, now| {
            instance.fire(shot(owner, THROWER, thrown, ([0.0; 3], aim), now), now)
        };
        let events = rig.outside(thrown, fire);
        let origin = match to(&events, 1)[..] {
            [WorldEvent::BulletFired { origin, .. }, ..] => *origin,
            ref told => panic!("{told:?}"),
        };
        (origin, events)
    };
    // A 3-block pillar 3.5 blocks ahead, aimed 18.2 degrees up at its top block: the bomb meets that
    // block's face, where from the feet + 1.0 it passed over.
    rig.wall(&[[4, 32, 0], [4, 33, 0], [4, 34, 0]]);
    let still = [0.0; 3];
    let pillar = ([0.5, GROUND, 0.5], still);
    let (origin, mut events) = throw(&mut rig, pillar, [1.0, 0.328, 0.0], (0, 100));
    assert_eq!(origin, [1.25, GROUND + 0.5, 0.5]);
    for ms in (140..=500).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let blasts: Vec<[f32; 3]> = born(&events)
        .iter()
        .filter(|view| view.prefab == prefab_key(BOMB_BLAST))
        .map(|view| view.position)
        .collect();
    let [at] = blasts[..] else {
        panic!("{events:?}");
    };
    assert!((3.9..=4.0).contains(&at[0]), "{at:?}");
    assert!((GROUND + 2.0..GROUND + 3.0).contains(&at[1]), "{at:?}");
    // The real client's throws 1 and 4, from the client's own feet: standing in the open,
    // and standing 0.35 from a stone face at x 36, which pulls the origin back as far as the
    // bone went in. Then a made-up walk at 4 blocks a second, its feet carried on 0.1 s.
    rig.wall(&[[36, 86, -9]]);
    let heading = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [sin, -0.2, cos]
    };
    let walking = ([0.5, 85.001, 0.5], [4.0, 0.0, 0.0]);
    #[rustfmt::skip]
    let cases = [
        ((1000, 1100), ([0.5, 85.001, 0.5], still), -32.40, [0.0981, 85.501, 1.1332]),
        ((1500, 1600), ([35.6535, 86.0007, -8.2908], still), 104.04, [35.6428, 86.5007, -8.3775]),
        ((2000, 2100), walking, 0.0, [0.9, 85.501, 1.25]),
    ];
    for (times, moved, degrees, expected) in cases {
        let (origin, _) = throw(&mut rig, moved, heading(degrees), times);
        assert!(distance(origin, expected) < 2e-4, "{origin:?} {expected:?}");
    }
    // The lancer's bone: its release pose standing, as the real client's throw 8 (ψ 42.48 degrees) left;
    // its rest pose walking, carried 0.1 s on, and 0.1 s back for a move that came after the throw.
    let lancer = ThrowPoint {
        rest: [0.0, 1.0, 1.5],
        release: [-0.456, 1.921, -0.664],
    };
    let mut rig = bomb_rig(36.0, -46.0, Some(lancer));
    rig.join(1);
    #[rustfmt::skip]
    let cases = [
        ((1000, 1100), ([0.5, 85.001, 0.5], still), [0.1076, 85.9615, 0.4091]),
        ((1500, 1600), walking, [1.4065, 85.501, 1.0531]),
        ((2100, 2000), walking, [0.6065, 85.501, 1.0531]),
    ];
    for (times, moved, expected) in cases {
        let (origin, _) = throw(&mut rig, moved, heading(42.48), times);
        assert!(distance(origin, expected) < 2e-4, "{origin:?} {expected:?}");
    }
}
