//! A renew and a swept sphere, a hit's f20, and the triggers of shots, jumps and dodges.

use super::*;

const ROOTER: &str = "abilities/test/rooter";
const ROOT_BULLET: &str = "abilities/test/root_bullet";
const SWORD: &str = "abilities/test/sword";
const SWORD_BULLET: &str = "abilities/test/sword_bullet";
const RENEW: &str = "abilities/test/renew";

const BIG_BULLET: &str = "abilities/test/big_bullet";

/// A sword's 0x1C8 renews a held root alone, and its swept sphere meets a mob beside its way.
#[test]
fn sword_renew_restarts_held_root() {
    use libretrv_content::tables::Renew;
    let gun = |path: &str, bullet: &str, pierces| {
        let mut gun = shooter(100.0, 1.0);
        gun.path = prefab_key(path);
        if let UseKind::Shooter(shooter) = &mut gun.kind {
            (shooter.bullets, shooter.pierces_bodies) = (vec![prefab_key(bullet)], pierces);
        }
        gun
    };
    let mut big = projectile(BIG_BULLET, 0x40F, None, hit(100, ""), 0.0);
    big.projectile.as_mut().unwrap().body = Some(MeleeShape::Sphere { radius: 2.0 });
    let root = |stat| Modifier {
        stat,
        ..crate::mobs::sheet::slow(0.0, "stasisblade", Modifier::DEFAULT_FLAGS)
    };
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: vec![root(8), root(9)],
        holder_is_source: false,
    });
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(DASH_SNARE), prefab_key(DASH_GUARD)],
        ..ApplyEffects::default()
    });
    let renew = EffectDetail::Renew(Renew {
        effects: vec![prefab_key(DASH_SNARE)],
        by_source: false,
    });
    let prefabs = vec![
        effect(DASH_SPAWN, 0x5C, 0.0, &[], list),
        effect(DASH_SNARE, 0x110, 2.0, &[], snare),
        bare(DASH_GUARD, 2.0),
        projectile(ROOT_BULLET, 0x40F, None, hit(100, DASH_SPAWN), 0.0),
        projectile(SWORD_BULLET, 0x40F, None, hit(100, RENEW), 0.0),
        effect(RENEW, 0x1C8, -1.0, &[], renew),
        big,
    ];
    let guns = vec![
        gun(ROOTER, ROOT_BULLET, false),
        gun(SWORD, SWORD_BULLET, true),
        gun(BIG, BIG_BULLET, true),
    ];
    let mut rig = Rig::new(guns, prefabs);
    assert!(rig.view().content().abilities.engine_ready(SWORD));
    let alice = rig.join(1);
    rig.join(2);
    // Out of the mobs' sight, on Alice's line along x, C beside it.
    let [a, b] = [40.5, 43.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    let c = rig.mob_at(testmob(), 46.5, 2.5);
    rig.place(2, 0.5, 200.5);
    let way = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
    let mut told: Vec<(u64, WorldEvent)> = Vec::new();
    for ms in (40..=4_200).step_by(40) {
        let fired = [(40, ROOTER), (1_560, SWORD), (2_520, BIG)];
        let mut events = match fired.iter().find(|(at, _)| *at == ms) {
            Some((_, gun)) => rig.outside(ms, |instance, now| {
                instance.fire(shot(alice, gun, 1, way, now), now)
            }),
            None => Vec::new(),
        };
        events.extend(rig.tick(ms));
        told.extend(to(&events, 1).into_iter().map(|event| (ms, event.clone())));
    }
    // A's root and guard, its renew and B's; nothing on C.
    let added: Vec<(EntityId, &str, EntityId, Instant)> = (told.iter())
        .filter_map(|(_, event)| match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                start,
                ..
            } => Some((*holder, prefab.as_str(), *effect, *start)),
            _ => None,
        })
        .collect();
    let names: Vec<(EntityId, &str)> = added.iter().map(|&(holder, p, ..)| (holder, p)).collect();
    let [rooting, guarding, renewing] = [DASH_SNARE, DASH_GUARD, RENEW].map(prefab_key);
    let wanted = [
        (a, &rooting),
        (a, &guarding),
        (a, &renewing),
        (b, &renewing),
    ];
    assert_eq!(names, wanted.map(|(holder, p)| (holder, p.as_str())));
    let ((snare, rooted), guard) = ((added[0].2, added[0].3), added[1].2);
    // The snare alone restarts, 1.5 s on.
    let refreshed: Vec<(EntityId, EntityId, Instant)> = (told.iter())
        .filter_map(|(_, event)| match event {
            WorldEvent::EffectRefreshed {
                holder,
                effect,
                start,
                ..
            } => Some((*holder, *effect, *start)),
            _ => None,
        })
        .collect();
    let [(holder, effect, renewed)] = refreshed[..] else {
        panic!("one refresh: {refreshed:?}");
    };
    assert_eq!((holder, effect), (a, snare));
    let secs = |from: Instant, to: Instant| to.saturating_duration_since(from).as_secs_f32();
    assert!((1.4..1.6).contains(&secs(rooted, renewed)));
    // The guard goes 2 s after the root, the snare 2 s after its renew.
    let removed = |effect: EntityId| {
        let gone = told.iter().find(|(_, event)| {
            matches!(event, WorldEvent::EffectRemoved { effect: gone, .. } if *gone == effect)
        });
        rig.at(gone.expect("removed").0)
    };
    assert!((2.0..2.08).contains(&secs(rooted, removed(guard))));
    assert!((2.0..2.08).contains(&secs(renewed, removed(snare))));
    // The sword, a point, hits A and B; the sphere meets C too.
    let hit = |from: u64, until: u64| -> Vec<EntityId> {
        let during = told.iter().filter(|(ms, _)| (from..until).contains(ms));
        let hits = during.filter_map(|(_, event)| match event {
            WorldEvent::MobHit { mob, .. } => Some(*mob),
            _ => None,
        });
        hits.collect()
    };
    assert_eq!(hit(1_560, 2_520), [a, b]);
    assert!(hit(2_520, 4_240).contains(&c));
}

/// A hit's f20 goes on its shooter, refreshed by each hit, and none comes from a block.
#[test]
fn hit_f20_refreshes_on_shooter() {
    const SPAWNER: &str = "abilities/test/slowfall_spawner";
    const FALL: &str = "abilities/test/slowfall";
    const STEADY: &str = "abilities/test/stability";
    let mut bullet = bullet(0.25, "");
    if let Some(projectile) = bullet.projectile.as_mut() {
        projectile.hit = DamageParameters {
            second_effect: prefab_key(SPAWNER),
            ..hit(0, "")
        };
    }
    let list = ApplyEffects {
        effects: vec![prefab_key(FALL), prefab_key(STEADY)],
        ..ApplyEffects::default()
    };
    let stability = StatEffect {
        modifiers: vec![modifier(6, 1, 100.0, "")],
        holder_is_source: false,
    };
    let prefabs = vec![
        bullet,
        effect(SPAWNER, 0x5C, 0.0, &[], EffectDetail::Apply(list)),
        refreshable(effect(FALL, 0x1F8, 3.25, &[], EffectDetail::Other)),
        refreshable(effect(
            STEADY,
            0x110,
            3.25,
            &[],
            EffectDetail::Stats(stability),
        )),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    rig.wall(&[[-2, 33, 0]]);
    let from = [0.5, 33.2, 0.5];
    // The effect events on Alice told to `session`: (prefab, id, refreshed).
    let on_alice = |events: &[Outgoing], session| -> Vec<(String, EntityId, bool)> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    map: EffectMap::F1,
                    prefab,
                    caster,
                    ..
                } if *holder == alice && *caster == alice => Some((prefab.clone(), *effect, false)),
                WorldEvent::EffectRefreshed { holder, effect, .. } if *holder == alice => {
                    Some((String::new(), *effect, true))
                }
                WorldEvent::EffectAdded { holder, .. } if *holder == alice => {
                    panic!("{event:?}")
                }
                _ => None,
            })
            .collect()
    };
    // What Alice's hits, which deal nothing, struck.
    let struck = |events: &[Outgoing]| -> Vec<EntityId> {
        to(events, 1)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::NothingDealt { target, .. } => Some(*target),
                _ => None,
            })
            .collect()
    };
    // A bullet that stops on the block gives nothing.
    fired(&rig.fire(alice, from, [-1.0, 0.0, 0.0], 1, 0));
    let blocked = ticks(&mut rig, 40, 80);
    assert!(gone(&blocked).len() == 1 && on_alice(&blocked, 1).is_empty());
    // The first hit on the mob: both on Alice, told to both players, none on the mob.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 2, 80));
    let first = ticks(&mut rig, 120, 160);
    assert_eq!(struck(&first), [mob]);
    let added = on_alice(&first, 1);
    assert_eq!(on_alice(&first, 2), added);
    let names: Vec<&str> = added.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(names, [prefab_key(FALL), prefab_key(STEADY)]);
    let ids: Vec<EntityId> = added.iter().map(|(_, id, _)| *id).collect();
    // Whether either player is told of an effect added to the mob.
    let on_mob = |events: &[Outgoing]| {
        [1, 2].into_iter().any(|session| {
            to(events, session).into_iter().any(
                |event| matches!(event, WorldEvent::EffectAdded { holder, .. } if *holder == mob),
            )
        })
    };
    assert!(!on_mob(&first));
    // The second, 120 ms later and while the mob still sleeps, refreshes both in place.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 3, 200));
    let second = ticks(&mut rig, 240, 240);
    assert!(struck(&second) == [mob] && !on_mob(&second));
    let refreshed: Vec<(EntityId, bool)> = (on_alice(&second, 2).into_iter())
        .map(|(_, id, refreshed)| (id, refreshed))
        .collect();
    assert_eq!(refreshed, [(ids[0], true), (ids[1], true)]);
    // Both go 3.25 s after the second hit, not the first.
    rig.registry
        .despawn_mobs(SessionId(1), rig.at(280))
        .unwrap();
    let removed = |events: &[Outgoing]| -> Vec<EntityId> {
        to(events, 2)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EffectRemoved { holder, effect, .. } if *holder == alice => {
                    Some(*effect)
                }
                _ => None,
            })
            .collect()
    };
    assert!(removed(&ticks(&mut rig, 320, 3_440)).is_empty());
    assert_eq!(removed(&ticks(&mut rig, 3_480, 3_520)), ids);
}

/// Lucky Shot's triggers skip a blocked hit, execute a low victim once, and a dodge removes.
#[test]
fn lucky_shots_triggers_execute_and_dodge() {
    const PROC: &str = "abilities/test/proc";
    const EXECUTE: &str = "abilities/test/execute";
    const ON_DODGE: &str = "abilities/test/on_dodge";
    const LUCKY: &str = "abilities/test/lucky";
    const GLIDE: &str = "abilities/test/glide";
    const SNIPE: &str = "abilities/test/snipe";
    const REMOVE: &str = "abilities/test/remove";
    const PLAIN: &str = "abilities/test/plain";
    const PLAIN_SHOOTER: &str = "abilities/test/plain_shooter";
    let mut bullet = bullet(0.25, "");
    bullet.tags = vec!["blocked".to_owned(), "snipe".to_owned()];
    if let Some(projectile) = bullet.projectile.as_mut() {
        projectile.hit = hit(300, "");
    }
    let sphere = Some(MeleeShape::Sphere { radius: 0.25 });
    let plain = projectile(PLAIN, 0x40F, sphere, hit(50, ""), 0.0);
    let mut plain_shooter = shooter(30.0, 1.0);
    plain_shooter.path = prefab_key(PLAIN_SHOOTER);
    if let UseKind::Shooter(shooter) = &mut plain_shooter.kind {
        shooter.bullets = vec![prefab_key(PLAIN)];
    }
    let (_, proc) = worn_trigger(PROC, LUCKY, |heard| {
        (heard.on_dealt, heard.cooldown) = (true, 5.0);
        heard.blocked_tags = vec!["blocked".to_owned()];
    });
    let (_, execute) = worn_trigger(EXECUTE, SNIPE, |heard| {
        (heard.on_low_victim, heard.health_share, heard.on_holder) = (true, 0.35, false);
        heard.dealt_tag = "snipe".to_owned();
    });
    let (_, on_dodge) = worn_trigger(ON_DODGE, REMOVE, |heard| heard.on_begin = 20);
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let snipe = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(1, ""),
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let mut snipe = effect(SNIPE, 0x138, 0.1, &[], snipe);
    snipe.tags = vec!["snipe".to_owned()];
    let mut glide = bare(GLIDE, -1.0);
    glide.tags = vec!["glide".to_owned()];
    let remove = EffectDetail::Remove(Remove {
        paths: vec![prefab_key(LUCKY)],
        tags: vec!["glide".to_owned()],
    });
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: [PROC, EXECUTE, ON_DODGE, GLIDE].map(prefab_key).to_vec(),
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = vec![
        bullet,
        plain,
        proc,
        execute,
        on_dodge,
        snipe,
        glide,
        bare(LUCKY, 10.0),
        effect(REMOVE, 0x2F6, -1.0, &[], remove),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 1.0), plain_shooter, charm], prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.7), 1)[0];
    let worn = rig.registry.wear(
        SessionId(1),
        vec![(1, prefab_key(CHARM))],
        Vec::new(),
        rig.at(0),
    );
    // What Bob is told of effects on `holder`: (prefab, id) of each add, and each removal's id.
    let told = |events: &[Outgoing], holder: EntityId| {
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectAdded {
                    holder: on,
                    prefab,
                    effect,
                    ..
                } if *on == holder => added.push((prefab.clone(), *effect)),
                WorldEvent::EffectRemoved {
                    holder: on, effect, ..
                } if *on == holder => removed.push(*effect),
                _ => {}
            }
        }
        (added, removed)
    };
    let mut worn = told(&worn, alice).0.into_iter();
    let (_, glide) = worn
        .find(|(name, _)| *name == prefab_key(GLIDE))
        .expect("told");
    // The mob's health after each hit Alice lands, as she is told, to a tenth.
    let health = |events: &[Outgoing]| -> Vec<f64> {
        let hits = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobHit {
                mob: on,
                health_after,
                ..
            } if *on == mob => Some((health_after * 10.0).round() / 10.0),
            _ => None,
        });
        hits.collect()
    };
    let mut shoot = |path: &str, draw: u64, ms: u64| {
        let aim = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
        let mut events = rig.outside(ms, |instance, now| {
            instance.fire(shot(alice, path, draw, aim, now), now)
        });
        events.extend(ticks(&mut rig, ms + 40, ms + 160));
        events
    };
    // A blocked hit to 700.7 gives no buff, nor an execute; a plain one to 650.7 gives the buff.
    let blocked = shoot(SHOOTER, 1, 0);
    assert_eq!(
        (health(&blocked), told(&blocked, alice)),
        (vec![700.7], (vec![], vec![]))
    );
    let plain = shoot(PLAIN_SHOOTER, 2, 160);
    let (buff, _) = told(&plain, alice);
    let [(ref name, lucky)] = buff[..] else {
        panic!("{buff:?}")
    };
    assert!(health(&plain) == [650.7] && *name == prefab_key(LUCKY));
    // A snipe hit to 350.7, truncated to the 350 of 1000.7 * 0.35, executes once; one to 49.7 too.
    for (draw, ms, left) in [(3, 320, 350.7), (4, 480, 49.7)] {
        let sniped = shoot(SHOOTER, draw, ms);
        assert_eq!(health(&sniped), [left, left - 1.0], "{ms}");
        assert_eq!(told(&sniped, mob).0.len(), 1, "{ms}");
    }
    // A block from the bag removes nothing; the dodge removes the buff and the glide, a second
    // nothing.
    let mut other = |counter, path: &str, slot_type, ms| {
        let path = path.to_owned();
        let input = AbilityInput::Other {
            counter,
            path,
            slot_type,
        };
        rig.input(1, ms, input);
        told(&ticks(&mut rig, ms + 40, ms + 80), alice)
    };
    assert_eq!(
        other(5, "placeable/block/test/stone", None, 640),
        (vec![], vec![])
    );
    assert_eq!(
        other(6, "ability_dodge", Some(20), 760),
        (vec![], vec![lucky, glide])
    );
    assert_eq!(other(7, "ability_dodge", Some(20), 880), (vec![], vec![]));
}

/// A jump adds or refreshes the glide, a `Landed` trigger never fires, and a dodge ends it.
#[test]
fn jump_refreshes_glide_dodge_ends() {
    const JUMP: &str = "abilities/test/jump_trigger";
    const LANDED: &str = "abilities/test/landed_trigger";
    const GLIDE: &str = "abilities/test/glide";
    const LANDING: &str = "abilities/test/landing";
    const ON_DODGE: &str = "abilities/test/on_dodge";
    const REMOVE: &str = "abilities/test/remove";
    let jump = |path, applies, phase| {
        let applies = by_holder(applies);
        let detail = EffectDetail::JumpTrigger {
            applies,
            phase,
            field_1: false,
        };
        effect(path, 0x388, -1.0, &[], detail)
    };
    let (_, on_dodge) = worn_trigger(ON_DODGE, REMOVE, |heard| heard.on_begin = 20);
    let remove = EffectDetail::Remove(Remove {
        paths: vec![prefab_key(GLIDE)],
        tags: Vec::new(),
    });
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: [JUMP, LANDED, ON_DODGE].map(prefab_key).to_vec(),
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = vec![
        jump(JUMP, GLIDE, 0),
        jump(LANDED, LANDING, 2),
        on_dodge,
        refreshable(effect(GLIDE, 0x1F8, 5.0, &[], EffectDetail::Other)),
        bare(LANDING, 5.0),
        effect(REMOVE, 0x2F6, -1.0, &[], remove),
    ];
    let mut rig = Rig::new(vec![charm], prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    let worn = rig.registry.wear(
        SessionId(1),
        vec![(1, prefab_key(CHARM))],
        Vec::new(),
        rig.at(0),
    );
    // What Bob is told of effects on Alice: the prefab of each add, the id of each refresh and
    // each removal.
    let told = |events: &[Outgoing]| {
        let (mut added, mut refreshed, mut removed) = (Vec::new(), Vec::new(), Vec::new());
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    prefab,
                    effect,
                    ..
                } if *holder == alice => {
                    added.push((prefab.clone(), *effect));
                }
                WorldEvent::EffectRefreshed { holder, effect, .. } if *holder == alice => {
                    refreshed.push(*effect);
                }
                WorldEvent::EffectRemoved { holder, effect, .. } if *holder == alice => {
                    removed.push(*effect);
                }
                _ => {}
            }
        }
        (added, refreshed, removed)
    };
    let worn = told(&worn).0;
    assert!(
        worn.iter()
            .all(|(prefab, _)| *prefab == prefab_key(ON_DODGE)),
        "{worn:?}"
    );
    let jumped = told(&rig.input(1, 400, AbilityInput::Jumped));
    let [(ref prefab, glide)] = jumped.0[..] else {
        panic!("{jumped:?}")
    };
    assert!(*prefab == prefab_key(GLIDE) && jumped.1.is_empty() && jumped.2.is_empty());
    // A second jump 3 s on refreshes it in place; it ends at 8.4 s, within a tick.
    let mut later = told(&ticks(&mut rig, 440, 3_360));
    assert_eq!(later, (vec![], vec![], vec![]));
    assert_eq!(
        told(&rig.input(1, 3_400, AbilityInput::Jumped)),
        (vec![], vec![glide], vec![])
    );
    later = told(&ticks(&mut rig, 3_440, 8_360));
    assert_eq!(later, (vec![], vec![], vec![]));
    assert_eq!(
        told(&ticks(&mut rig, 8_400, 8_440)),
        (vec![], vec![], vec![glide])
    );
    // The next jump adds a fresh one, which the dodge ends.
    let again = told(&rig.input(1, 9_000, AbilityInput::Jumped)).0;
    let [(_, glide)] = again[..] else {
        panic!("{again:?}")
    };
    let dodge = AbilityInput::Other {
        counter: 1,
        path: "ability_dodge".to_owned(),
        slot_type: Some(20),
    };
    rig.input(1, 9_100, dodge);
    assert_eq!(
        told(&ticks(&mut rig, 9_120, 9_160)),
        (vec![], vec![], vec![glide])
    );
}

/// A jump or a placed block stops the player's energy regeneration for 1.5 s.
#[test]
fn jump_and_place_pause_regen() {
    use crate::{ContainerKind, ItemStack};
    const STOP: &str = "abilities/stop_energy_regen";
    let set_zero = Modifier {
        stat: ENERGY_REGEN as i64,
        op: 2,
        amount: 0.0,
        label: "stopenergyregen".to_owned(),
        ..cast_slow()
    };
    let stats = StatEffect {
        modifiers: vec![set_zero],
        holder_is_source: false,
    };
    let mut stop = refreshable(effect(STOP, 0x110, 1.5, &[], EffectDetail::Stats(stats)));
    stop.tags = vec!["transient".to_owned()];
    let mut rig = Rig::new(Vec::new(), vec![stop]);
    let data = &rig.registry.content().data;
    assert_eq!(data.player_jump_effects(), [STOP]);
    assert_eq!(data.player_place_effects(), [STOP]);
    let energetic = |mut seed: PlayerSeed| {
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed.base_stats[ENERGY_REGEN] = 50.0;
        seed
    };
    let alice = rig.join_seeded(1, energetic);
    rig.join(2);
    // What `session` is told of `of`'s effects: mods put on and taken off, adds and refreshes.
    let told_of = |of: EntityId, events: &[Outgoing], session| {
        let mut seen = Vec::new();
        for event in to(events, session) {
            match event {
                WorldEvent::EffectStatsChanged { player, change, .. } if *player == of => {
                    seen.extend(change.added.iter().map(|(_, m)| format!("+{}", m.label)));
                    seen.extend(change.removed.iter().map(|_| "-".to_owned()));
                }
                WorldEvent::EffectAdded { holder, .. } if *holder == of => {
                    seen.push("added".to_owned());
                }
                WorldEvent::EffectRefreshed { holder, patch, .. } if *holder == of => {
                    seen.push(format!("refreshed, patch {patch}"));
                }
                _ => {}
            }
        }
        seen
    };
    let told = |events: &[Outgoing], session| told_of(alice, events, session);
    let energy = |rig: &Rig, ms| {
        let player = rig.view().player_state(SessionId(1)).unwrap();
        player.energy_at(rig.at(ms)).value()
    };
    rig.outside(0, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(20, stats);
    });
    ticks(&mut rig, 40, 360);
    let jumped = rig.input(1, 400, AbilityInput::Jumped);
    for session in [1, 2] {
        assert_eq!(told(&jumped, session), ["+stopenergyregen"]);
    }
    // Her energy stands still from the first tick after the jump.
    ticks(&mut rig, 440, 440);
    let still = energy(&rig, 440);
    assert!(still > 20.0, "{still}");
    let quiet = ticks(&mut rig, 480, 1_360);
    assert!(told(&quiet, 1).is_empty() && told(&quiet, 2).is_empty());
    assert!(near(energy(&rig, 1_400), still), "{}", energy(&rig, 1_400));
    let again = rig.input(1, 1_400, AbilityInput::Jumped);
    assert_eq!(told(&again, 1), ["refreshed, patch false"]);
    assert!(told(&again, 2).is_empty());
    // It comes off 1.5 s after the second jump, within a tick, and her energy grows again.
    let quiet = ticks(&mut rig, 1_440, 2_880);
    assert!(told(&quiet, 1).is_empty() && told(&quiet, 2).is_empty());
    let off = ticks(&mut rig, 2_920, 2_920);
    for session in [1, 2] {
        assert_eq!(told(&off, session), ["-"]);
    }
    ticks(&mut rig, 2_960, 4_000);
    assert!(energy(&rig, 4_000) > still + 4.0);
    // A block placed from the bag puts the same on its placer, told to everyone.
    let block = "placeable/block/textured/stone_01";
    let starter = vec![(ContainerKind::Build, 0, ItemStack::new(block, 5))];
    let carol = rig.join_seeded(3, |seed| energetic(seed).with_starter_items(starter));
    let at = BlockPos::new(6, 33, 6);
    let placed = rig
        .registry
        .place_held_block(SessionId(3), at, Block::Palette(STONE), block, None)
        .unwrap();
    assert!(placed.change.is_some());
    for session in [1, 3] {
        let told = told_of(carol, &placed.events, session);
        assert_eq!(told, ["+stopenergyregen"]);
    }
}

/// A trigger's f20 takes off what its begin put on at any end of that use.
#[test]
fn f20_reverts_at_use_end() {
    const TRIGGER: &str = "abilities/test/ice_trigger";
    const CONVERT: &str = "abilities/test/convert_ice";
    let flame = AbilityUse {
        slot_type: Some(18),
        ..shooter(30.0, 1.0)
    };
    let trigger = Trigger {
        on_begin: 18,
        removes_at_end: true,
        ..hearing(by_holder(CONVERT))
    };
    // The three cells ahead of her feet, (0, 31, 1) to (0, 31, 3), stone (kind 3).
    let convert = libretrv_content::tables::BlockTransformer {
        cells: Cells::Shape {
            shape: MeleeShape::Box {
                size: [0.5, 0.5, 2.5],
            },
            offset: [0.0, -0.5, 2.0],
            air: false,
        },
        kinds: [vec![3], Vec::new()],
        supported: false,
        refused_flags: 2,
        put: libretrv_content::tables::PutBlock::Placeable(
            "placeable/block/glass/black_01".to_owned(),
        ),
        spare_holder: false,
        flags: [1, 0],
        lasts: Some(20.0),
        cap: None,
        period: 0.1,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    let prefabs = vec![
        bullet(0.25, ""),
        effect(TRIGGER, 0x12C, -1.0, &[], EffectDetail::Trigger(trigger)),
        effect(CONVERT, 0x1F4, -1.0, &[], EffectDetail::Convert(convert)),
    ];
    let mut rig = Rig::new(vec![flame], prefabs);
    let (alice, _) = (rig.join(1), rig.join(2));
    let ahead = [1, 2, 3].map(|z| BlockPos::new(0, 31, z));
    let protected = ahead[1];
    rig.outside(0, |instance, now| {
        let mut cell = instance.cell_at(protected, true).expect("stone");
        assert_eq!(cell.kind, 3);
        cell.data |= 2 << 29;
        instance.transient.set(protected, cell);
        instance
            .sim
            .apply((alice, alice, None), TRIGGER, Via::Hit, now);
    });
    let begin = |counter| begin(77, counter, SHOOTER);
    let end = |counter| end(counter, SHOOTER);
    let convert = prefab_key(CONVERT);
    let added = |told: &[Outgoing]| -> Vec<EntityId> {
        let added = to(told, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                ..
            } if *holder == alice && *prefab == convert => Some(*effect),
            _ => None,
        });
        added.collect()
    };
    let removed = |told: &[Outgoing]| -> Vec<EntityId> {
        let removed = to(told, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectRemoved { holder, effect, .. } if *holder == alice => Some(*effect),
            _ => None,
        });
        removed.collect()
    };
    let changed = |told: &[Outgoing]| -> Vec<(BlockPos, Block)> {
        let changes = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| (c.pos, c.block))),
            _ => None,
        });
        changes.flatten().collect()
    };
    let glass = Block::Palette(BlockId(2));
    // Begin, then the tick: held and told, two cells of glass.
    rig.input(1, 10, begin(1));
    let told = rig.tick(40);
    let [ice] = added(&told)[..] else {
        panic!("{told:?}");
    };
    let put = changed(&told);
    assert_eq!(put, [(ahead[0], glass), (ahead[2], glass)]);
    // The End takes it off, told; nothing is put after, and the cells go back 20 s after.
    let ended = rig.input(1, 100, end(1));
    assert_eq!(removed(&ended), [ice]);
    let later: Vec<Outgoing> = [140, 1_000, 19_000]
        .into_iter()
        .flat_map(|ms| rig.tick(ms))
        .collect();
    assert!(changed(&later).is_empty(), "{later:?}");
    let back = changed(&rig.tick(20_080));
    assert_eq!(
        back.iter().map(|(pos, _)| *pos).collect::<Vec<_>>(),
        [ahead[0], ahead[2]]
    );
    assert!(
        back.iter()
            .all(|(_, block)| *block == Block::Palette(STONE))
    );
    // A begin and its end before a tick: nothing put on, no cell changed.
    let mut told = rig.input(1, 20_100, begin(2));
    told.extend(rig.input(1, 20_110, end(2)));
    told.extend(rig.tick(20_120));
    assert_eq!((added(&told), changed(&told)), (vec![], vec![]));
    // trvd's take-back of a third begin takes it off as an End.
    rig.input(1, 20_200, begin(3));
    let [again] = added(&rig.tick(20_240))[..] else {
        panic!("no converter");
    };
    let taken = rig.input(1, 20_260, AbilityInput::Cancel { counter: 3 });
    assert_eq!(removed(&taken), [again]);
    // Its item leaving the bar mid-use takes a fourth begin's off as an End.
    rig.input(1, 20_300, begin(4));
    let [last] = added(&rig.tick(20_340))[..] else {
        panic!("no converter");
    };
    let gone = rig.registry.cancel_gone(SessionId(1), &[], rig.at(20_360));
    assert_eq!(removed(&gone), [last]);
}
