//! The finder and the finder tree.

use super::*;

#[test]
fn finder_caps_5_by_team() {
    let mut rig = Rig::new(vec![], vec![]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let seed = MobSeed::new("testmob", Data::builtin(), 1000.0);
    let mut near_mobs = rig.mobs(1, seed.clone(), 5);
    near_mobs.extend(rig.mobs(1, seed.clone(), 5));
    // One mob beyond the finder's radius, and bob beside alice.
    rig.place(2, 40.5, 0.5);
    let far = rig.mobs(2, seed, 1)[0];
    rig.place(2, 2.5, 0.5);
    let hostile = finder_of(5, 6.0, &[HOSTILE, HURTABLE], RANDOM);
    let first = rig.find(alice, &hostile, 0);
    assert_eq!(first.len(), 5);
    let mut distinct = first.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 5);
    assert!(first.iter().all(|found| near_mobs.contains(found)));
    assert!(!first.contains(&far) && !first.contains(&bob) && !first.contains(&alice));
    // At random: the next pick differs.
    assert_ne!(first, rig.find(alice, &hostile, 0));
    // All, in the source's order, for a count below 0.
    let all = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
    assert_eq!(rig.find(alice, &all, 0), near_mobs);
    // Hurtable alone outside PvP: the mobs, never the caster's side.
    let hurtable = finder_of(-1, 6.0, &[HURTABLE], NONE);
    assert_eq!(rig.find(alice, &hurtable, 0), near_mobs);
    // A mob caster's: the players, never another mob.
    assert_eq!(rig.find(near_mobs[0], &hurtable, 0), [alice, bob]);
    // A friendly filter takes the caster's side, the caster not among them.
    let friendly = finder_of(-4, 8.0, &[FRIENDLY], NONE);
    assert_eq!(rig.find(alice, &friendly, 0), [bob]);
    // A class the engine does not run passes none.
    let unknown = finder_of(-1, 8.0, &["testunknownclass"], NONE);
    assert!(rig.find(alice, &unknown, 0).is_empty());
}

const BIG_CHILL: &str = "abilities/test/big_chill";
const FROST_SPAWNER: &str = "abilities/test/frost_spawner";
const FROST: &str = "abilities/test/frost";
const FREEZE: &str = "abilities/test/freeze";

/// [`BIG_CHILL`]: a self-cast with f20 whose finder takes 5 hostile entities within 6 at random,
/// its f2 a 0x5C that applies [`FROST`], a damage over time whose start hit puts [`FREEZE`] on.
fn big_chill_rig() -> Rig {
    let mut chill = item_burst(FROST_SPAWNER);
    if let UseKind::SelfCast(cast) = &mut chill.kind {
        cast.field_20 = true;
    }
    let chill = AbilityUse {
        path: prefab_key(BIG_CHILL),
        components: vec![SELF_CAST_USE, FINDER_COMPONENT],
        finder: Some(finder_of(5, 6.0, &[HOSTILE, HURTABLE], RANDOM)),
        ..chill
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(FROST)],
        ..ApplyEffects::default()
    });
    let frost = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(10, FREEZE),
        interval: 0.5,
        ..over_time()
    }));
    let prefabs = vec![
        effect(FROST_SPAWNER, 0x5C, 0.0, &[], list),
        effect(FROST, 0x138, 3.5, &[], frost),
        bare(FREEZE, 3.5),
    ];
    Rig::new(vec![chill], prefabs)
}

#[test]
fn big_chill_takes_five_foes() {
    let mut rig = big_chill_rig();
    let alice = rig.join(1);
    rig.join(2);
    let mut near = rig.mobs(1, testmob(), 5);
    near.push(rig.mob_at(testmob(), 1.5, 4.5));
    near.push(rig.mob_at(testmob(), 1.5, -3.5));
    let far = rig.mob_at(testmob(), 7.5, 0.5);
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = rig.registry.set_ally(SessionId(1), npc, rig.t0).unwrap();
    let ally = ally.unwrap();
    let beside = rig.registry.ally_of(SessionId(1), rig.t0).unwrap().position;
    assert!(distance(beside, [0.5, GROUND, 0.5]) < 6.0, "{beside:?}");
    let begin = begin(77, 1, BIG_CHILL);
    let told = rig.input(1, 0, begin);
    // Each target in the finder's order: the damage over time in map f1 as an applier's, its
    // caster the player and its source -1, then its start hit, then the effect that hit puts in
    // map f0.
    let mut targets = Vec::new();
    let story: Vec<(&str, EntityId)> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                map,
                prefab,
                source,
                caster,
                transient,
                ..
            } if *prefab == prefab_key(FROST) => {
                assert_eq!((*map, *source, *caster), (EffectMap::F1, Some(-1), alice));
                assert!(*transient);
                targets.push(*holder);
                Some(("frost", *holder))
            }
            WorldEvent::MobHit { mob, attacker, .. } if *attacker == alice => Some(("hit", *mob)),
            WorldEvent::EffectAdded {
                holder,
                map: EffectMap::F0,
                prefab,
                ..
            } if *prefab == prefab_key(FREEZE) => Some(("freeze", *holder)),
            _ => None,
        })
        .collect();
    let chain: Vec<(&str, EntityId)> = targets
        .iter()
        .flat_map(|&target| [("frost", target), ("hit", target), ("freeze", target)])
        .collect();
    assert_eq!(story, chain);
    // 5 of the 7 within 6, never the mob at 7 nor the ally beside the caster.
    let mut distinct = targets.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 5, "{targets:?}");
    assert!(targets.iter().all(|target| near.contains(target)));
    assert!(!targets.contains(&far));
    let named = format!("{ally:?}");
    assert!(
        !told
            .iter()
            .any(|out| format!("{:?}", out.event).contains(&named)),
        "{told:?}"
    );
    // The dice could leave a listed ally or far mob out: the finder's own candidates never
    // hold them, under the hostile filter or the friendly one.
    let all = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
    let candidates = rig.find(alice, &all, 0);
    assert!(!candidates.contains(&ally) && !candidates.contains(&far));
    let friendly = finder_of(-1, 6.0, &[FRIENDLY], NONE);
    assert!(!rig.find(alice, &friendly, 0).contains(&ally));
}

// the finder tree

/// A 0x108's finder tests owners, sets and tags, and an owner-tested finder takes past its count.
#[test]
fn finder_tree_tests_owner_tags() {
    use libretrv_content::tables::{HAS_TAG, PREVENT_FILTER_TAG, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/tr5_{name}"));
    let tag = |tag: &str, owner| Filter::Class {
        name: HAS_TAG.to_owned(),
        tag: tag.to_owned(),
        owner,
    };
    let set = |all, members| Filter::Set { all, members };
    let in_ten = |count, filter| Finder {
        filter,
        ..finder_of(count, 10.0, &[], NONE)
    };
    let owned = || tag("t", TagOwner::Searcher);
    let owned_or_owner = || set(false, vec![owned(), Filter::class(IS_OWNER)]);
    let unpossessed = Filter::Class {
        name: PREVENT_FILTER_TAG.to_owned(),
        tag: "p".to_owned(),
        owner: TagOwner::Any,
    };
    let find_owner = Finder {
        shape: None,
        types: vec![0],
        everywhere: true,
        ..in_ten(-1, Filter::class(IS_OWNER))
    };
    let pulses = [
        ("owned", false, in_ten(3, owned_or_owner())),
        ("owned_kept", true, in_ten(3, owned_or_owner())),
        ("foe", false, in_ten(1, Filter::class(HOSTILE))),
        (
            "unpossessed",
            false,
            in_ten(-1, set(true, vec![owned(), unpossessed])),
        ),
        ("shared", false, in_ten(-1, tag("t", TagOwner::Shared))),
        ("owner", false, in_ten(-1, owned_or_owner())),
        ("far_owner", false, find_owner),
    ];
    let mut prefabs = vec![
        Prefab {
            path: path("minion"),
            tags: vec!["t".into()],
            at_spawn: Some(AtSpawn {
                inline: Vec::new(),
                effects: Vec::new(),
            }),
            lifetime: None,
            ..decoy()
        },
        Prefab {
            tags: vec!["p".into()],
            ..bare(&path("p"), -1.0)
        },
    ];
    for (name, keeps_holder, finder) in pulses {
        let pulse = Pulse {
            applies: Applies {
                effect: path(&format!("{name}_mark")),
                ..Applies::default()
            },
            period: 100.0,
            keeps_holder,
            ..still_pulse()
        };
        prefabs.push(Prefab {
            finder: Some(Box::new(finder)),
            ..effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        });
        prefabs.push(bare(&path(&format!("{name}_mark")), -1.0));
    }
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let mobs: BTreeSet<EntityId> = [(4.5, 0.5), (0.5, 4.5)]
        .map(|(x, z)| rig.mob_at(standing_mob(), x, z))
        .into();
    let minion_path = path("minion");
    let born = |rig: &mut Rig, owner, x: f32, ms| {
        let events = rig.spawn(EntitySpawn::new(&minion_path, [x, GROUND, 2.5], owner), ms);
        sown(&events)[0].entity
    };
    let a = [1.5, 2.5, 3.5, 4.5].map(|x| born(&mut rig, alice, x, 100));
    // Bob's b1, tagged `t` too.
    born(&mut rig, bob, 0.5, 100);
    rig.outside(140, |instance, now| {
        instance
            .sim
            .apply((a[1], alice, None), &path("p"), Via::Applier, now)
    });
    let mut ms = 200;
    let mut marks = |rig: &mut Rig, holder: EntityId, name: &str| -> BTreeSet<EntityId> {
        ms += 80;
        let applied = rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((holder, holder, None), &path(name), Via::Applier, now)
        });
        let events = [applied.events, rig.tick(ms + 40)].concat();
        let mark = path(&format!("{name}_mark"));
        holders(&to(&events, 1), &mark).into_iter().collect()
    };
    let all_a: BTreeSet<EntityId> = a.into();
    // All four of Alice's, past the count of 3, not Bob's; Alice herself only with s2.f4.
    assert_eq!(marks(&mut rig, alice, "owned"), all_a);
    let with_alice = all_a.iter().copied().chain([alice]).collect();
    assert_eq!(marks(&mut rig, alice, "owned_kept"), with_alice);
    // Another finder keeps its cut: one mob of the two.
    let foe = marks(&mut rig, alice, "foe");
    assert!(foe.len() == 1 && foe.is_subset(&mobs), "{foe:?}");
    // Hers that do not hold `p`.
    assert_eq!(
        marks(&mut rig, alice, "unpossessed"),
        [a[0], a[2], a[3]].into()
    );
    // a1's: those of its owner but itself, not Bob's; then its owner alone.
    assert_eq!(marks(&mut rig, a[0], "shared"), [a[1], a[2], a[3]].into());
    assert_eq!(marks(&mut rig, a[0], "owner"), [alice].into());
    // Kind 0 over a `Chunk` f1 of type 0: the owner anywhere.
    rig.place(1, 40.5, 0.5);
    assert_eq!(marks(&mut rig, a[1], "far_owner"), [alice].into());
}

/// An `EntityType` sort orders a finder's finds by its list before the cut.
#[test]
fn type_sort_orders_before_cut() {
    use libretrv_content::tables::{HAS_TAG, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/so6_{name}"));
    let owned_or_owner = Filter::Set {
        all: false,
        members: vec![
            Filter::Class {
                name: HAS_TAG.to_owned(),
                tag: "t".to_owned(),
                owner: TagOwner::Searcher,
            },
            Filter::class(IS_OWNER),
        ],
    };
    let sorted = |count, filter: &Filter, types: [i64; 2]| Finder {
        filter: filter.clone(),
        sort_types: types.into(),
        ..finder_of(count, 10.0, &[], finder::ENTITY_TYPE)
    };
    let friendly = Filter::class(FRIENDLY);
    let pulses = [
        ("minions_first", true, sorted(-1, &owned_or_owner, [44, 0])),
        ("players_first", true, sorted(-1, &owned_or_owner, [0, 44])),
        ("one_creature", true, sorted(1, &friendly, [44, 0])),
        ("friends", false, finder_of(-1, 10.0, &[FRIENDLY], NONE)),
    ];
    let mut prefabs = vec![Prefab {
        path: path("minion"),
        tags: vec!["t".into()],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: None,
        ..decoy()
    }];
    for (name, keeps_holder, finder) in pulses {
        let pulse = Pulse {
            applies: Applies {
                effect: path(&format!("{name}_mark")),
                ..Applies::default()
            },
            period: 100.0,
            keeps_holder,
            ..still_pulse()
        };
        prefabs.push(Prefab {
            finder: Some(Box::new(finder)),
            ..effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        });
        prefabs.push(bare(&path(&format!("{name}_mark")), -1.0));
    }
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let minion = path("minion");
    let mut born = |owner, x: f32| {
        let events = rig.spawn(EntitySpawn::new(&minion, [x, GROUND, 2.5], owner), 100);
        sown(&events)[0].entity
    };
    let (m1, m2) = (born(alice, 1.5), born(bob, 3.5));
    let mut ms = 200;
    let mut marks = |holder: EntityId, name: &str| -> Vec<EntityId> {
        ms += 80;
        let applied = rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((holder, holder, None), &path(name), Via::Applier, now)
        });
        let events = [applied.events, rig.tick(ms + 40)].concat();
        let mark = path(&format!("{name}_mark"));
        holders(&to(&events, 1), &mark).into_iter().collect()
    };
    // Hers and herself, in the list's order; neither Bob nor his.
    assert_eq!(marks(alice, "minions_first"), [m1, alice]);
    assert_eq!(marks(alice, "players_first"), [alice, m1]);
    // Sorted before the cut: of Alice, Bob, m1 and m2, a minion.
    assert_eq!(marks(alice, "one_creature"), [m1]);
    // m1's finds its owner, and leaves out itself alone.
    let friends = marks(m1, "friends");
    assert!(friends.contains(&alice) && friends.contains(&m2) && !friends.contains(&m1));
}

/// A taunt's finder turns its caster's walkers to its holder, and its end clears it.
#[test]
fn taunt_finder_turns_walkers_to_holder() {
    use libretrv_content::tables::{HAS_TAG, TAUNT_COMPONENT, TagOwner, Taunt};
    const FOCUS: &str = "abilities/test/so7_focus";
    let walker = Prefab {
        path: prefab_key("abilities/test/so7_walker"),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        sequences: Vec::new(),
        tags: vec![NO_AGGRO.into(), "t".into()],
        // A holder of effects, so of its tags.
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        ..chicken()
    };
    let focus = Prefab {
        finder: Some(Box::new(Finder {
            types: vec![44],
            filter: Filter::Class {
                name: HAS_TAG.to_owned(),
                tag: "t".to_owned(),
                owner: TagOwner::Searcher,
            },
            ..finder_of(-1, 25.0, &[], NONE)
        })),
        ..effect(
            FOCUS,
            TAUNT_COMPONENT,
            2.0,
            &[],
            EffectDetail::Taunt(Taunt { taunter: 0 }),
        )
    };
    let mut rig = Rig::new(vec![item_burst(FOCUS)], vec![walker.clone(), focus]);
    assert!(rig.view().content().abilities.engine_ready(BURST));
    let (alice, bob, carol) = (rig.join(1), rig.join(2), rig.join(3));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 12.5, 0.5);
    rig.place(3, -9.5, 0.5);
    let b = rig.mob_at(standing_mob(), 4.5, 0.5);
    let a = rig.mob_at(testmob(), -7.5, 0.5);
    let mut born = |owner, x: f32| {
        let events = rig.spawn(EntitySpawn::new(&walker.path, [x, GROUND, 0.5], owner), 100);
        sown(&events)[0].entity
    };
    let (w, w2) = (born(alice, 1.5), born(bob, 11.5));
    // The states told of each of `ids` in the ticks of `span`, with their times.
    let run = |rig: &mut Rig, span: std::ops::RangeInclusive<u64>| {
        let mut seen: BTreeMap<EntityId, Vec<(u64, MobState)>> = BTreeMap::new();
        for ms in span.step_by(40) {
            for event in to(&rig.tick(ms), 1) {
                let (id, state) = match event {
                    WorldEvent::WalkerState { minion, state, .. } => (*minion, *state),
                    WorldEvent::MobState { mob, state } => (*mob, *state),
                    _ => continue,
                };
                seen.entry(id).or_default().push((ms, state));
            }
        }
        seen
    };
    let chase = |target| MobState::Chase { target };
    let last = |seen: &BTreeMap<EntityId, Vec<(u64, MobState)>>, id| {
        seen.get(&id)
            .and_then(|states| states.last())
            .map(|&(_, state)| state)
    };
    let before = run(&mut rig, 140..=960);
    assert_eq!(last(&before, w), Some(chase(b)), "{before:?}");
    assert_eq!(last(&before, w2), Some(chase(b)), "{before:?}");
    assert_eq!(last(&before, a), Some(chase(carol)), "{before:?}");
    rig.outside(1_000, |instance, now| {
        let put = instance.sim.apply((a, alice, None), FOCUS, Via::Hit, now);
        assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
    });
    let mut during = run(&mut rig, 1_040..=1_960);
    // Alice beside a, on its far side from Carol, before the end.
    let at = rig.outside(2_000, |instance, now| {
        instance.sim.ents.brain[&a].ai.position(now)
    });
    rig.place(1, at[0] + 0.4, at[2]);
    for (id, states) in run(&mut rig, 2_000..=2_960) {
        during.entry(id).or_default().extend(states);
    }
    let w_states = during.remove(&w).unwrap_or_default();
    assert!(
        matches!(w_states[..], [(ms, state)] if ms <= 1_080 && state == chase(a)),
        "{w_states:?}"
    );
    assert!(
        !during.contains_key(&w2) && !during.contains_key(&a),
        "{during:?}"
    );
    let after = run(&mut rig, 3_000..=3_080);
    assert_eq!(
        after.get(&a).map(Vec::as_slice),
        Some(&[(3_040, chase(alice))][..])
    );
}
