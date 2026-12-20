//! The cooldown watcher and the death-save block.

use super::*;

/// A prefab path of the Revenant's made-up rig.
fn rv5(name: &str) -> String {
    prefab_key(&format!("abilities/test/rv5_{name}"))
}

/// A rig of Alice's death save T, its cooldown watcher W and the block B (`pvp_only`), a still mob
/// 6 off and a watcher; PvP is `pvp`.
fn watched_rig(pvp_only: bool, pvp: bool) -> (Rig, EntityId, EntityId) {
    let (mut charm, on_save) = worn_trigger(&rv5("t"), &rv5("o"), |heard| {
        (heard.on_saved, heard.cooldown) = (true, 20.0);
    });
    if let UseKind::ItemEffects(worn) = &mut charm.kind {
        worn.effects.push(rv5("w"));
    }
    let list = |effects: Vec<String>, held| {
        EffectDetail::Apply(ApplyEffects {
            effects,
            held,
            ends_children: true,
            ..ApplyEffects::default()
        })
    };
    let cure = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.5,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let watch = EffectDetail::CooldownWatch {
        applies: Applies {
            effect: rv5("h"),
            by_holder: true,
            ..Applies::default()
        },
        key: rv5("o"),
    };
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let lethal = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(1_000_000, ""),
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let (payload, marks) = (vec![rv5("cure")], vec![rv5("k"), rv5("b")]);
    let block = EffectDetail::SaveBlock { pvp_only };
    let prefabs = vec![
        on_save,
        effect(&rv5("o"), 0x5C, f32::MIN, &[], list(payload, false)),
        effect(&rv5("cure"), 0x1D6, f32::MIN, &[], cure),
        effect(&rv5("w"), 0x2B0, -1.0, &[], watch),
        effect(&rv5("h"), 0x5C, -1.0, &[], list(marks, true)),
        bare(&rv5("k"), 30.0),
        effect(&rv5("b"), 0x2C4, -1.0, &[], block),
        effect(&rv5("l"), 0x138, 0.01, &[], lethal),
    ];
    let mut rig = Rig::new(vec![charm], prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    if pvp {
        rig.pvp();
    }
    let mob = rig.mob_at(standing_mob(), 0.5, 6.5);
    rig.place(1, 0.5, 0.5);
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    (rig, alice, mob)
}

/// The mob's lethal hit on Alice at `ms` (a 0x138's start hit), and three ticks: what they tell,
/// whether she was saved, and her health's share of her most after.
fn rv5_blow(
    rig: &mut Rig,
    (alice, mob): (EntityId, EntityId),
    ms: u64,
) -> (Vec<Outgoing>, bool, f64) {
    let mut told = rig.outside(ms, |instance, now| {
        instance.apply_effect((alice, mob, None), &rv5("l"), Via::Applier, now)
    });
    for tick in 1..=3 {
        told.extend(rig.tick(ms + 40 * tick));
    }
    let saved = to(&told, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::PlayerHurt { victim, saved: Some(_), .. } if *victim == alice)
    });
    let health = rig.registry.player_health(SessionId(1)).unwrap();
    (told, saved, health.now / health.max)
}

/// The adds to `alice` of `marks` among `told`, as player 2 is told: their ids and prefabs.
fn added_of(told: &[Outgoing], alice: EntityId, marks: &[String]) -> (Vec<EntityId>, Vec<String>) {
    let adds = to(told, 2).into_iter().filter_map(|event| match event {
        WorldEvent::EffectAdded {
            holder,
            effect,
            prefab,
            ..
        } if *holder == alice && marks.contains(prefab) => Some((*effect, prefab.clone())),
        _ => None,
    });
    adds.collect()
}

/// A cooldown watcher holds a death save's block from its cooldown's start to its completion.
#[test]
fn cooldown_watcher_holds_death_save_block() {
    let marks = [rv5("k"), rv5("b")];
    let (mut rig, alice, mob) = watched_rig(false, false);
    let (told, saved, share) = rv5_blow(&mut rig, (alice, mob), 100);
    let cooled = to(&told, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::CooldownStarted { player, started }
            if *player == alice && started.path == rv5("o"))
    });
    assert!(saved && cooled && (0.45..=0.55).contains(&share), "{share}");
    assert_eq!(added_of(&told, alice, &marks).1, marks);
    let (_, saved, share) = rv5_blow(&mut rig, (alice, mob), 1_100);
    assert!(!saved && share == 0.0, "{share}");
    // A fresh Alice: the completion, about 20.2 s on, ends both, told.
    let (mut rig, alice, mob) = watched_rig(false, false);
    let (told, ..) = rv5_blow(&mut rig, (alice, mob), 100);
    let (held, _) = added_of(&told, alice, &marks);
    let mut ends = Vec::new();
    for ms in (240..=20_400).step_by(40) {
        for event in to(&rig.tick(ms), 2) {
            if let WorldEvent::EffectRemoved { effect, .. } = event
                && held.contains(effect)
            {
                ends.push(ms);
            }
        }
    }
    assert!(
        ends.len() == 2 && ends.iter().all(|ms| (20_000..=20_400).contains(ms)),
        "{ends:?}"
    );
    let (_, saved, share) = rv5_blow(&mut rig, (alice, mob), 20_500);
    assert!(saved && share > 0.0);
    // B of f2: removed at once outside PvP, held in it.
    for pvp in [false, true] {
        let (mut rig, alice, mob) = watched_rig(true, pvp);
        let (told, ..) = rv5_blow(&mut rig, (alice, mob), 100);
        assert_eq!(
            added_of(&told, alice, &marks).1,
            marks[..1 + usize::from(pvp)]
        );
        let (_, saved, share) = rv5_blow(&mut rig, (alice, mob), 1_100);
        assert!(saved == !pvp && (share > 0.0) == !pvp, "{pvp} {share}");
    }
}

/// The install's Vengeful Spirits brings its wraith, heal and buff at a death save in PvP.
#[test]
fn wraith_heals_at_death_save() {
    let Some(real) = installed() else {
        return;
    };
    let spirit = |name: &str| format!("abilities/spirittank/{name}");
    let revenant = real.classes.by_key("spirittank").expect("held").id;
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    rig.pvp();
    (rig.registry)
        .switch_class(&mut rig.store, SessionId(1), revenant)
        .unwrap();
    let worn = vec![(15, spirit("passive_spiritcharge"))];
    rig.registry
        .switch_wear(SessionId(1), worn, Vec::new(), rig.at(0));
    let (mut events, _) = lethal_blow(&mut rig, 2, alice, 100);
    events.extend(ticks(&mut rig, 180, 400));
    let wraith = to(&events, 2).into_iter().any(|event| {
        matches!(event, WorldEvent::MinionSpawned(view)
            if view.owner == alice && view.prefab == spirit("passive_minion"))
    });
    let health = rig.registry.player_health(SessionId(1)).unwrap();
    let share = health.now / health.max;
    let (buff, _) = added_of(
        &events,
        alice,
        &[spirit("passive_effect_show_cooldown_effect")],
    );
    let added = buff.first().copied();
    assert!(
        wraith && (0.45..=0.55).contains(&share) && added.is_some(),
        "{share}"
    );
    let gone = to(&ticks(&mut rig, 440, 76_000), 2).into_iter().any(
        |event| matches!(event, WorldEvent::EffectRemoved { effect, .. } if Some(*effect) == added),
    );
    assert!(gone);
}

/// A player's `Bone` spawn stands at its class skeleton's rest pose.
#[test]
fn bone_spawn_uses_rest_pose() {
    let place = SpawnPrefabs {
        place: libretrv_content::tables::BONE.into(),
        bone: Some("VFX_head".into()),
        launch: Some(libretrv_content::tables::BoneLaunch {
            velocity: [0.0, 0.0, 10.0],
            factor: [1.0, 1.0],
            yaw: [0.0, 0.0],
            level: false,
        }),
        prefabs: vec![prefab_key(BULLET)],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    let head = "abilities/test/rv6_head";
    let prefabs = vec![
        effect(head, 0x11A, -1.0, &[], EffectDetail::Spawn(place)),
        bullet_with(None),
    ];
    let scale = Data::builtin().player_scale();
    let rest = SwingSample {
        time: 0.0,
        position: [0.0, 1.7 / scale, 0.2 / scale],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let keys = libretrv_content::tables::CreatureKeys::default();
    let keys = keys.with_rest("class/knight", "VFX_head", rest);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| WorldContent {
        keys,
        ..content
    });
    let alice = rig.join(1);
    let (feet, east) = (
        Position::new(10.0, GROUND, 10.0),
        Rotation::new(std::f32::consts::FRAC_PI_2, 0.0),
    );
    rig.registry
        .move_player(SessionId(1), feet, east, [0.0; 3])
        .unwrap();
    let told = rig.outside(0, |instance, now| {
        instance.apply_effect((alice, alice, None), head, Via::Applier, now)
    });
    let [view] = born(&told)[..] else {
        panic!("{told:?}");
    };
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 0.01);
    assert!(near(view.position, [10.2, GROUND + 1.7, 10.0]), "{view:?}");
    assert!(
        near(view.velocity.expect("flies"), [10.0, 0.0, 0.0]),
        "{view:?}"
    );
}
