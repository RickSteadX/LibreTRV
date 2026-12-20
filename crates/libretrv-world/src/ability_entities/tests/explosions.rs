//! Explosions, spawns and birth effects.

use super::*;

const SHUNNED: &str = "abilities/test/shunned";

/// The tag of [`IMPACT`]'s prefab in the birth-effects test, which [`SHUNNED`] is immune to.
const IMPACT_TAG: &str = "test_impact_tag";

#[test]
fn explosion_hits_mobs_in_radius() {
    let mut rig = Rig::new(vec![], vec![blast(BLAST, 3.2, 100)]);
    let alice = rig.join(1);
    rig.join(2);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 4);
    rig.place(2, 2.5, 0.5);
    // 2.0, 2.83, 2.83 and 4.12 blocks from the mobs; its caster and bob, on its side outside PvP,
    // stand 1 away. Born at a tick's instant, as what the tick's effects spawn is, it waits for
    // the next tick.
    let birth = rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 40);
    let blast = born(&birth)[0].entity;
    assert!(mobs_hit(&birth).is_empty());
    assert!(mobs_hit(&rig.tick(40)).is_empty());
    let first = rig.tick(80);
    let mut hit = mobs_hit(&first);
    hit.sort();
    assert_eq!(hit, mobs[..3]);
    assert!(players_hurt(&first).is_empty());
    assert!(gone(&first).is_empty());
    let second = rig.tick(120);
    assert!(mobs_hit(&second).is_empty());
    assert_eq!(gone(&second), [(blast, [1.5, GROUND, 0.5])]);
}

#[test]
fn explosion_caps_targets_nearest_first() {
    let mut rig = Rig::new(vec![], vec![blast(SMALL_BLAST, 3.2, 2)]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 5);
    // 2, 2.83, 2.83, 1 and 1 blocks away: the last two spawned.
    rig.spawn(EntitySpawn::new(SMALL_BLAST, [5.5, GROUND, 0.5], alice), 0);
    assert_eq!(mobs_hit(&rig.tick(40)), [mobs[3], mobs[4]]);
}

#[test]
fn explosion_effect_has_no_source() {
    let mut rig = Rig::new(
        vec![],
        vec![blast_with(BLAST, 3.2, 100, CHILL), bare(CHILL, 2.0)],
    );
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 4);
    // The 3 mobs within reach, the nearest first (the explosions test above).
    rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
    let hit = rig.tick(40);
    let told = to(&hit, 1);
    assert_eq!(mobs_hit(&hit), mobs[..3]);
    // Each hit's effect follows it, cast by the explosion's caster, with no source (the
    // 21 adds of icicledrop_effect_snare had none).
    for &mob in &mobs[..3] {
        let at = told
            .iter()
            .position(|event| matches!(event, WorldEvent::MobHit { mob: hit, .. } if *hit == mob))
            .unwrap();
        assert!(
            matches!(
                told[at + 1],
                WorldEvent::EffectAdded { holder, map: EffectMap::F0, source: None, caster, from, prefab, .. }
                    if *holder == mob && *caster == alice && *from == alice && *prefab == prefab_key(CHILL)
            ),
            "{:?}",
            told[at + 1]
        );
        let held: Vec<_> = rig.view().effects().on(mob).collect();
        assert_eq!(held.len(), 1);
        assert_eq!((held[0].map, held[0].source), (EffectMap::F0, None));
    }
    assert!(rig.view().effects().on(mobs[3]).next().is_none());
}

/// An explosion that hits 3 mobs puts its f20 on its caster once, not once for each.
#[test]
fn explosion_f20_hits_caster_once() {
    let mut boom = blast(BLAST, 3.2, 100);
    if let Some(explosion) = boom.explosion.as_mut() {
        explosion.hit.second_effect = prefab_key(CHILL);
    }
    let mut rig = Rig::new(vec![], vec![boom, bare(CHILL, 2.0)]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 4);
    rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
    let hit = rig.tick(40);
    assert_eq!(mobs_hit(&hit), mobs[..3]);
    let on_alice = to(&hit, 1).into_iter().filter(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, .. }
            | WorldEvent::EffectRefreshed { holder, .. } if *holder == alice)
    });
    assert_eq!(on_alice.count(), 1);
}

// spawns and birth effects

#[test]
fn birth_effects_drop_silently() {
    let at_spawn = AtSpawn {
        inline: vec![
            InlineEffect {
                class: "spawneffectseffect".to_owned(),
                effects: vec![prefab_key(MARK)],
                prefab: None,
            },
            InlineEffect {
                class: "testunknownclass".to_owned(),
                effects: vec![prefab_key(OTHER)],
                prefab: None,
            },
        ],
        // SHUNNED is immune to the entity's own prefab tag: CanApply refuses it.
        effects: vec![prefab_key(BLAST_SPAWNER), prefab_key(SHUNNED)],
    };
    let mut tagged = impact(0.2, Some(at_spawn));
    tagged.tags = vec![IMPACT_TAG.to_owned()];
    let mut rig = Rig::new(
        vec![],
        vec![
            tagged,
            bare(MARK, 5.0),
            bare(OTHER, 5.0),
            effect(SHUNNED, 0x1D2, 5.0, &[IMPACT_TAG], EffectDetail::Bare),
            spawner(BLAST_SPAWNER, BLAST, &[]),
            blast(BLAST, 3.2, 100),
        ],
    );
    let alice = rig.join(1);
    let place = [0.5, GROUND, 3.5];
    let birth = rig.spawn(EntitySpawn::new(IMPACT, place, alice), 0);
    // Its birth, its held effect in it and no add of its own, then the explosion it spawned.
    assert!(
        !to(&birth, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::EffectAdded { .. }))
    );
    let [entity, explosion] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    let id = entity.entity;
    let source = i64::try_from(id.0 + 1).ok();
    assert!(matches!(
        &entity.effects[..],
        [BirthEffect { prefab, caster, from, source: s, transient: true, team: PLAYER_TEAM, component: 0x1D2, .. }]
            if *prefab == prefab_key(MARK) && *caster == alice && *from == id && *s == source
    ));
    // Its id + 1 names nothing: neither its effect nor the explosion it spawned.
    assert!(entity.effects[0].effect.0 > id.0 + 1 && explosion.entity.0 > id.0 + 1);
    assert_eq!(
        (
            explosion.prefab.as_str(),
            explosion.parent,
            explosion.caster,
            explosion.position
        ),
        (prefab_key(BLAST).as_str(), Some(id), alice, place)
    );
    // Its prefab holds no 0x0E: it takes its spawner's one stat.
    assert_eq!(
        explosion.stats.as_ref().map(|stats| stats.listed.clone()),
        Some(vec![1])
    );
    let held: Vec<String> = rig
        .view()
        .effects()
        .on(id)
        .map(|effect| effect.prefab.clone())
        .collect();
    assert_eq!(held, [prefab_key(MARK)]);
    // An add on it after its birth, which no engine path makes, names it as the effect's f2.
    let later = rig.outside(0, |instance, now| {
        instance.apply_effect((id, alice, None), OTHER, Via::Applier, now)
    });
    assert!(matches!(
        to(&later, 1)[..],
        [WorldEvent::EffectAdded { holder, caster, from, .. }]
            if *holder == id && *caster == alice && *from == id
    ));
    // It goes at the first tick past 0.2 s, telling no removal of its effects.
    for ms in [40, 80, 120, 160, 200] {
        let events = rig.tick(ms);
        assert!(!gone(&events).iter().any(|(gone, _)| *gone == id), "{ms}");
    }
    let removal = rig.tick(240);
    assert_eq!(gone(&removal), [(id, place)]);
    assert!(
        !to(&removal, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::EffectRemoved { .. }))
    );
    assert_eq!(rig.view().effects().on(id).count(), 0);
    assert!(
        rig.outside(240, |instance, now| {
            instance.apply_effect((id, alice, None), OTHER, Via::Applier, now)
        })
        .is_empty()
    );
}

#[test]
fn pinata_holder_gets_no_spawner() {
    let mut rig = Rig::new(
        vec![],
        vec![
            spawner(BLAST_SPAWNER, BLAST, &["pinata_abuse_prevention"]),
            blast(BLAST, 3.2, 100),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let tagged = Prefab {
        tags: vec!["pinata_abuse_prevention".into()],
        ..Prefab::default()
    };
    let seed = MobSeed {
        prefab: Some(Arc::new(tagged)),
        ..MobSeed::new("testpinata", Data::builtin(), 1000.0)
    };
    let pinata = rig.mobs(1, seed, 1)[0];
    let now = rig.at(0);
    let refused = rig
        .instance()
        .sim
        .apply((pinata, alice, None), BLAST_SPAWNER, Via::Hit, now);
    assert_eq!(
        refused.outcome(),
        Some(&Outcome::Refused(Refusal::Immune(
            "pinata_abuse_prevention".into()
        )))
    );
    assert!(refused.spawns.is_empty());
    assert!(born(&refused.events).is_empty());
    // Any other mob gets the explosion, at itself, named its parent.
    let spawned = rig.outside(0, |instance, now| {
        instance.apply_effect((mob, alice, None), BLAST_SPAWNER, Via::Hit, now)
    });
    assert!(matches!(
        born(&spawned)[..],
        [AbilityEntityView { parent: Some(parent), caster, position, .. }]
            if *parent == mob && *caster == alice && *position == [3.5, GROUND, 0.5]
    ));
    // So it does when the apply's spawns are run apart from it.
    let asked = rig
        .instance()
        .sim
        .apply((mob, alice, None), BLAST_SPAWNER, Via::Hit, now);
    let spawned = rig.outside(0, |instance, now| instance.run_spawns(asked.spawns, now));
    assert!(matches!(
        born(&spawned)[..],
        [AbilityEntityView { parent: Some(parent), .. }] if *parent == mob
    ));
}

#[test]
fn endless_entity_dies_with_mob() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, ""), ward(), impact(9.0, None)],
    );
    let alice = rig.join(1);
    let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 1)[0];
    let place = [0.5, GROUND, 3.5];
    let spawn = |prefab: &str, caster: EntityId| EntitySpawn::new(prefab, place, caster);
    let mobs = born(&rig.spawn(spawn(WARD, mob), 0))[0].entity;
    let timed = born(&rig.spawn(spawn(IMPACT, mob), 0))[0].entity;
    let players = born(&rig.spawn(spawn(WARD, alice), 0))[0].entity;
    // The mob dies of a bullet at the tick at 40 ms and goes 80 ms later. A second bullet on the
    // same line crosses it at 80 ms, dead and not yet gone, and flies on through it.
    let (from, toward) = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
    fired(&rig.fire(alice, from, toward, 1, 0));
    let (mut removed, mut went, mut second) = (None, Vec::new(), None);
    for ms in (1..=8).map(|k| 40 * k) {
        let events = rig.tick(ms);
        let left: Vec<EntityId> = gone(&events)
            .into_iter()
            .map(|(entity, _)| entity)
            .collect();
        let mob_gone = to(&events, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobRemoved { mob: gone, .. } if *gone == mob));
        // The one that would never go goes at the tick of its caster's removal, and only then.
        assert_eq!(left.contains(&mobs), mob_gone, "{ms}: {events:?}");
        if mob_gone {
            removed = Some(ms);
        }
        if ms > 40 {
            assert!(!mobs_hit(&events).contains(&mob), "{ms}: {events:?}");
        }
        went.extend(left);
        if ms == 40 {
            second = Some(fired(&rig.fire(alice, from, toward, 2, ms)));
        }
    }
    assert!(
        removed.is_some_and(|ms| ms > 80),
        "the mob stayed or went before the second bullet: {removed:?}"
    );
    assert!(!went.contains(&second.unwrap()), "{went:?}");
    // What runs out its time stays until then; what a player cast stays with the player.
    assert!(
        !went.contains(&timed) && !went.contains(&players),
        "{went:?}"
    );
}

/// NW12: a minion's held 0x5C puts a stat buff on its owner; the owner dies, and in
/// that same tick the minion goes (its 0x210 check, `Sim::owner_fails`) before the effects' tick.
/// The buff's end on the dead owner is told, so her client drops its stats.
#[test]
fn orphan_child_end_is_told() {
    let path = |name: &str| prefab_key(&format!("abilities/test/w4_{name}"));
    let keeps = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("buff")],
        held: true,
        ends_children: true,
        to_owner: true,
        ..ApplyEffects::default()
    });
    let buff = EffectDetail::Stats(StatEffect {
        modifiers: vec![modifier(12, 1, 1.0, "w4buff")],
        holder_is_source: false,
    });
    let pet = Prefab {
        path: path("pet"),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("keeps")],
        }),
        ..chicken()
    };
    let prefabs = vec![
        effect(&path("keeps"), 0x5C, -1.0, &[], keeps),
        effect(&path("buff"), 0x110, -1.0, &[], buff),
        pet,
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let born = rig.spawn(EntitySpawn::new(&path("pet"), [4.5, GROUND, 4.5], alice), 0);
    let pet = sown(&born)[0].entity;
    // Her stat changes told, by effect.
    let changed = |events: &[Outgoing]| -> Vec<EntityId> {
        let changes = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::EffectStatsChanged { player, effect, .. } if *player == alice => {
                Some(*effect)
            }
            _ => None,
        });
        changes.collect()
    };
    let [buff] = changed(&born)[..] else {
        panic!("{born:?}");
    };
    // Two spikes past the hit window: the first saved, the second her death; in that instant the
    // pet goes, as its owner check takes it at the tick's flights.
    rig.outside(300, |instance, now| instance.sim.spiked(alice, 100.0, now));
    let mut ended = rig.outside(700, |instance, now| {
        let mut events = instance.sim.spiked(alice, 100.0, now);
        assert!(instance.sim.ents.dead(alice));
        events.extend(instance.sim.despawn(pet));
        events
    });
    ended.extend(rig.tick(720));
    assert_eq!(changed(&ended), [buff], "{ended:?}");
}

/// NW14: a minion with a lifetime that a mob cast goes at the tick after its mob's removal, so it
/// never turns on the mobs; a player's of the same prefab lives on.
#[test]
fn lifetime_minion_dies_with_mob() {
    const PET: &str = "abilities/test/lifetime_pet";
    let pet = Prefab {
        path: prefab_key(PET),
        lifetime: Some(20.0),
        ..chicken()
    };
    let mut rig = Rig::new(vec![], vec![pet]);
    let alice = rig.join(1);
    let mob = rig.mobs(1, standing_mob(), 1)[0];
    let at = [4.5, GROUND, 4.5];
    let raised = |rig: &mut Rig, caster| {
        let events = rig.spawn(EntitySpawn::new(PET, at, caster), 0);
        sown(&events).first().map(|view| view.entity).unwrap()
    };
    let (mobs, hers) = (raised(&mut rig, mob), raised(&mut rig, alice));
    let mut went = Vec::new();
    for ms in [40, 80] {
        went.extend(gone(&rig.tick(ms)).into_iter().map(|(entity, _)| entity));
    }
    assert!(went.is_empty(), "both live while the mob does: {went:?}");
    rig.outside(100, |instance, now| instance.sim.remove_mob(mob, now));
    for ms in [120, 160] {
        went.extend(gone(&rig.tick(ms)).into_iter().map(|(entity, _)| entity));
    }
    assert_eq!(
        went,
        [mobs],
        "the mob's goes at the next tick, hers ({hers}) stays"
    );
}

#[test]
fn mob_bullet_hits_first_player() {
    use crate::mobs::{MobAttack, firefly_attack, firefly_bullet};

    let mut rig = Rig::new(vec![], vec![firefly_bullet()]);
    rig.join(1);
    let bob = rig.join(2);
    // On one line at z 0.5: the shooter at x 9.5, a live mob at 5.5, Bob at 2.5 with his ally
    // beside him at 3.5, and Alice at the spawn's 0.5. PvP is off.
    let shooting = testmob().with_attack(MobAttack::Ranged(firefly_attack()));
    let shooter = rig.mob_at(shooting.clone(), 9.5, 0.5);
    let mob = rig.mob_at(testmob(), 5.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = rig.registry.set_ally(SessionId(2), npc, rig.t0).unwrap();
    let ally = ally.unwrap();
    let beside = rig.registry.ally_of(SessionId(2), rig.t0).unwrap().position;
    assert!(near(beside[0], 3.5) && near(beside[2], 0.5), "{beside:?}");
    // It shoots along -x at the players' middle and is taken away at once; its bullet flies on.
    let (middle, speed) = (GROUND + 0.55, firefly_attack().speed);
    let mut told = rig.outside(0, |instance, now| {
        let (sim, blocks) = instance.sim_and_blocks();
        let way = (shooter, [9.5, middle, 0.5], [-speed, 0.0, 0.0]);
        let shot = sim.mob_shot(&blocks, way, now);
        assert!(sim.remove_mob(shooter, now).is_some());
        shot
    });
    let bullet = fired(&told);
    for ms in (1..=5).map(|k| 40 * k) {
        told.extend(rig.tick(ms));
    }
    // It passes the mob and the ally and hurts Bob alone, as its shooter would have.
    let hurt: Vec<(EntityId, EntityId, HitKind)> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                ..
            } => Some((*victim, *attacker, *kind)),
            _ => None,
        })
        .collect();
    assert_eq!(hurt, [(bob, shooter, HitKind::Mob)]);
    assert!(!mobs_hit(&told).contains(&mob), "{told:?}");
    let named = format!("EntityId({})", ally.0);
    let names = |out: &Outgoing| format!("{:?}", out.event).contains(&named);
    assert!(!told.iter().any(names), "{told:?}");
    // It goes on Bob's body, 0.001 off its surface.
    let [(entity, rest)] = gone(&told)[..] else {
        panic!("{told:?}");
    };
    assert_eq!(entity, bullet);
    let gap = Capsule::PLAYER.gap([2.5, GROUND, 0.5], rest);
    assert!(gap.abs() <= REST_OFFSET + 1e-3, "{gap}");
    // `!despawn` takes a second shooter's bullet in flight with it, and it hurts no one.
    let shooter = rig.mob_at(shooting, 9.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let bullet = fired(&rig.outside(200, |instance, now| {
        let (sim, blocks) = instance.sim_and_blocks();
        let way = (shooter, [9.5, middle, 0.5], [-speed, 0.0, 0.0]);
        sim.mob_shot(&blocks, way, now)
    }));
    let now = rig.at(200);
    let removed = rig.registry.despawn_mobs(SessionId(1), now).unwrap().events;
    assert_eq!(gone(&removed).first().map(|went| went.0), Some(bullet));
    let after: Vec<Outgoing> = (6..=10).flat_map(|k| rig.tick(40 * k)).collect();
    let hurt = |out: &Outgoing| matches!(out.event, WorldEvent::PlayerHurt { .. });
    assert!(!after.iter().any(hurt), "{after:?}");
}

#[test]
fn mobs_skip_entity_cap() {
    let mut rig = Rig::new(vec![], vec![ward()]);
    let alice = rig.join(1);
    // Mobs born of a prefab, as every kind's are.
    let seed = MobSeed {
        prefab: Some(Arc::default()),
        ..testmob()
    };
    let mobs = rig.mobs(1, seed, 3);
    // The cap's worth of entities is each born and told beside them, and the next one is not.
    let place = [0.5, GROUND, 3.5];
    let told: Vec<usize> = (0..=MAX_ENTITIES)
        .map(|_| born(&rig.spawn(EntitySpawn::new(WARD, place, alice), 0)).len())
        .collect();
    assert_eq!(told, [vec![1; MAX_ENTITIES], vec![0]].concat());
    // Taken away, each mob is told gone.
    let removed = rig.registry.despawn_mobs(SessionId(1), rig.at(40)).unwrap();
    let gone: Vec<EntityId> = to(&removed.events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobRemoved { mob, .. } => Some(*mob),
            _ => None,
        })
        .collect();
    assert_eq!(gone, mobs);
}
