//! Bare pickers, listed bare melee and fuel picks.

use super::*;

/// A listed bare picker's begin swings what it plays.
#[test]
fn bare_picker_swings_on_begin() {
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(Vec::new(), Vec::new());
    let mut client = PickerClient::new(&f);
    let (alice, picker) = (SessionId(1), bar_id(&f, BARE_PICKER));
    let due = tokio::time::Instant::now() + Duration::from_secs(1);
    client.begin(&mut f, picker, 1, BARE_PICKER);
    client.verify(&mut f, picker, 1, 18);
    assert!(drain(&mut to_bob).contains(&protocol::begin_interaction(41, picker as i64)));
    assert!(drain(&mut to_alice).is_empty());
    let attack = client.actions.attacks(due).remove(0);
    assert!(matches!(attack.strike, Strike::Swing { .. }));
    let path = attack.ability.clone().unwrap();
    assert_eq!(&path[..], BARE_SWORD.as_bytes());
    let hits = f.host.strike(
        &mut f.store,
        alice,
        attack.strike,
        Some(&path),
        Instant::now(),
    );
    let health = drain_frames(&mut to_bob)
        .iter()
        .flatten()
        .find_map(set_health);
    assert_eq!((hits, health), (1, Some((42, 1000 - 500))));
    drain(&mut to_alice);
    let inbox = f.host.inbox(alice).unwrap();
    client.verify(&mut f, picker, 1, 19);
    let cancelled = protocol::cancel_interaction(41, 1);
    assert!(drain(&mut to_alice).contains(&cancelled));
    assert!(drain(&mut to_bob).contains(&cancelled));
    assert_eq!(inbox.take_stopped(), [1]);
}

/// A listed bare melee runs on the engine with its cost and cooldown, its slow to its next swing.
#[test]
fn bare_melee_runs_on_engine() {
    use libretrv_content::tables::{
        AbilityUse, DamageParameters, EffectDetail, MELEE_COMPONENT, Melee, STUN_COMPONENT, Stun,
        UseKind, prefab_key,
    };
    const BASIC: &str = "abilities/zq/basic_slash";
    const SLAM: &str = "abilities/zq/slam";
    const HEAVE: &str = "abilities/zq/heave";
    const STUN: &str = "abilities/zq/slash_stun";
    const SMASH: &str = "abilities/zq/smash";
    let melee = |path: &str, slot, melee: Melee, on_hit: &str| {
        let hit = DamageParameters {
            on_hit: on_hit.to_owned(),
            ..ten()
        };
        AbilityUse {
            path: prefab_key(path),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(slot),
            kind: UseKind::Melee(melee),
            hits: vec![(MELEE_COMPONENT, 0, hit)],
            ..AbilityUse::default()
        }
    };
    let (charges, cast_modifiers) = (1, vec![slow(0.7)]);
    let swinging = Melee {
        cast_modifiers,
        charges,
        ..Melee::default()
    };
    let slam = Melee {
        cost: 20,
        cooldown: 2.0,
        charges,
        ..Melee::default()
    };
    let heave = Melee {
        cost: 150,
        charges,
        ..Melee::default()
    };
    let more = vec![
        melee(BASIC, 1, swinging, &prefab_key(STUN)),
        melee(SLAM, 2, slam, ""),
        melee(HEAVE, 3, heave, ""),
    ];
    let detail = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let stun = effect_prefab(STUN, vec![STUN_COMPONENT], 1.0, detail);
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, vec![stun]);
    let mut client = PickerClient::new(&f);
    let (alice, inbox) = (SessionId(1), f.host.inbox(SessionId(1)).unwrap());
    let fae = beside_a_fae(&mut f, &mut to_alice, &mut to_bob);
    let (ms, began) = (Duration::from_millis, client.base);
    let at = |late| tokio::time::Instant::from_std(began + ms(late));
    let ids = [BASIC, SLAM, HEAVE].map(|path| bar_id(&f, path));
    // As the game connection posts them: the strikes of a use the engine does not run fall away.
    let strike = |f: &mut Fixture, client: &mut PickerClient, late, path: &str| {
        let attacks = client.actions.attacks(at(late));
        let ours = attacks
            .iter()
            .filter(|a| a.ability.as_deref() == Some(path.as_bytes()))
            .filter(|a| !f.host.unrun_melee(alice, a.ability.as_deref(), a.counter));
        let ours: Vec<_> = ours.collect();
        let hits = ours.into_iter().map(|a| {
            f.host.strike(
                &mut f.store,
                alice,
                a.strike.clone(),
                Some(path.as_bytes()),
                Instant::now(),
            )
        });
        hits.collect::<Vec<usize>>()
    };
    // Held 1 s: the begin and the mod on, one swing's hit at 0.3 s, the stun on the mob, then
    // the end and the mod off.
    client.begin(&mut f, ids[0], 1, BASIC);
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, ids[0] as i64)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1, "the mod on");
    assert!(strike(&mut f, &mut client, 290, BASIC).is_empty());
    assert_eq!(strike(&mut f, &mut client, 310, BASIC), [1]);
    let (stunned, _) = map_patches(&drain(&mut to_bob), fae, 0);
    let stunned: Vec<&String> = stunned.iter().map(|(_, path, _)| path).collect();
    assert_eq!(stunned, [&prefab_key(STUN)]);
    client.late = ms(1000);
    client.end(&mut f, 1);
    assert!(drain(&mut to_bob).contains(&protocol::end_interaction(41)));
    // The swing begun at 0.8 s, before the end, hits at 1.1 s; none begins after it.
    assert_eq!(strike(&mut f, &mut client, 1400, BASIC), [1]);
    f.host.think(&mut f.store, began + ms(1650));
    assert_eq!(
        deltas(&drain(&mut to_bob), 41, 0x0E).len(),
        1,
        "the mod off"
    );
    assert!(strike(&mut f, &mut client, 1990, BASIC).is_empty());
    // A click of the slam: 20 spent and its cooldown told at once, one strike at its hit.
    client.late = ms(2000);
    drain(&mut to_alice);
    client.begin(&mut f, ids[1], 2, SLAM);
    client.late = ms(2100);
    client.end(&mut f, 2);
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 80)));
    assert_eq!(cooldowns_started(&told, 41), [(prefab_key(SLAM), 2.0)]);
    assert_eq!(strike(&mut f, &mut client, 2310, SLAM), [1]);
    assert!(strike(&mut f, &mut client, 3000, SLAM).is_empty());
    // A click within the cooldown, then one below 0 energy: each cancelled at its deadline, its
    // strike stopped, and one that falls before the connection hears strikes nothing.
    for (late, counter) in [(2500, 3), (5000, 5)] {
        client.late = ms(late);
        if counter == 5 {
            client.begin(&mut f, ids[2], 4, HEAVE);
            client.end(&mut f, 4);
        }
        drain(&mut to_alice);
        client.begin(&mut f, ids[1], counter, SLAM);
        client.end(&mut f, counter);
        f.host.think(&mut f.store, began + ms(late + 300));
        assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, counter)));
        assert_eq!(inbox.take_stopped(), [counter]);
        assert!(strike(&mut f, &mut client, late + 1000, SLAM).is_empty());
        client.actions.stop_swings(counter);
    }
    // A slam begun under the heave's id is no bar item's: cancelled at once, its swings stopped.
    client.late = ms(7000);
    client.begin(&mut f, ids[2], 6, SLAM);
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 6)));
    assert_eq!(inbox.take_stopped(), [6]);
    // The slows' ends.
    let melee = |path: &str, slot, amount| {
        let (cast_modifiers, charges) = (vec![slow(amount)], 1);
        AbilityUse {
            path: prefab_key(path),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(slot),
            kind: UseKind::Melee(Melee {
                cast_modifiers,
                charges,
                ..Melee::default()
            }),
            ..AbilityUse::default()
        }
    };
    let more = vec![
        melee(BASIC, 1, 0.7),
        melee(SLAM, 2, 0.1),
        melee(SMASH, 3, 0.1),
    ];
    let swung = |mut swing: libretrv_content::tables::SwingPath| {
        if swing.ability == prefab_key(SMASH) {
            swing.events.push((0.6, "interruptible".to_owned()));
        }
        swing
    };
    let (mut f, _to_alice, mut to_bob) = bare_picker_kit_swung(more, Vec::new(), swung, |_| {});
    let mut client = PickerClient::new(&f);
    let (ms, began) = (Duration::from_millis, client.base);
    let ids = [BASIC, SLAM, SMASH].map(|path| bar_id(&f, path));
    let mut slows = || deltas(&drain(&mut to_bob), 41, 0x0E).len();
    let cases = [
        (0, 1, 0, 1000, 1600),
        (2000, 2, 0, 2050, 2800),
        (3000, 3, 1, 3100, 3800),
    ];
    for (begin, counter, k, end, off) in cases {
        let path = [BASIC, SLAM][k];
        client.late = ms(begin);
        client.begin(&mut f, ids[k], counter, path);
        assert_eq!(slows(), 1, "{path} at {begin}: the mod on");
        client.late = ms(end);
        client.end(&mut f, counter);
        assert_eq!(slows(), 0, "{path} at {end}: the mod kept");
        f.host.think(&mut f.store, began + ms(off - 50));
        assert_eq!(slows(), 0, "{path}: kept to {off}");
        f.host.think(&mut f.store, began + ms(off + 50));
        assert_eq!(slows(), 1, "{path}: off past {off}");
    }
    client.late = ms(4000);
    client.begin(&mut f, ids[0], 4, BASIC);
    client.late = ms(5000);
    client.end(&mut f, 4);
    slows();
    client.late = ms(5200);
    client.begin(&mut f, ids[1], 5, SLAM);
    assert_eq!(slows(), 2, "the basic's mod off, the slam's on");
    f.host.think(&mut f.store, began + ms(5650));
    assert_eq!(slows(), 0, "nothing at the basic's next-swing point");
    client.late = ms(5700);
    client.end(&mut f, 5);
    f.host.think(&mut f.store, began + ms(6100));
    slows();
    // The smash's hit struck, as the connection's tick finds it, before its End.
    client.late = ms(7000);
    client.begin(&mut f, ids[2], 6, SMASH);
    let at = tokio::time::Instant::from_std(began + ms(7400));
    let attacks = client.actions.attacks(at);
    let smash = attacks.iter().filter(|a| a.counter == Some(6));
    assert_eq!(smash.count(), 1, "the smash's hit");
    client.late = ms(7450);
    client.end(&mut f, 6);
    assert_eq!(slows(), 1, "the smash's mod on, and kept at its End");
    f.host.think(&mut f.store, began + ms(7550));
    assert_eq!(slows(), 0, "the smash: kept to 7600");
    f.host.think(&mut f.store, began + ms(7650));
    assert_eq!(slows(), 1, "the smash: off past 7600");
}

/// A fuel pick or a sword's list spends, strikes and cools as its data says.
#[test]
fn fuel_pick_follows_its_data() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, DamageInfo, EffectDetail, FUEL_PICK_USE, FuelPick,
        HealingParameters, ITEM_EFFECTS_USE, ItemEffects, MELEE_COMPONENT, Melee, Modifier,
        SWAP_COMPONENT, SelfCast, StatEffect, Trigger, UseKind, prefab_key,
    };
    const PICKER: &str = "abilities/zq/blast";
    const BEAM: &str = "abilities/zq/eye_beam";
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(0.0, prefab_key(BEAM))],
        ..FuelPick::default()
    };
    let hit = ten();
    let (cost, charges) = (30, 1);
    let more = vec![
        AbilityUse {
            path: prefab_key(PICKER),
            components: vec![FUEL_PICK_USE],
            slot_type: Some(1),
            kind: UseKind::FuelPick(pick),
            ..AbilityUse::default()
        },
        AbilityUse {
            path: prefab_key(BEAM),
            components: vec![MELEE_COMPONENT],
            slot_type: Some(24),
            kind: UseKind::Melee(Melee {
                cost,
                charges,
                ..Melee::default()
            }),
            hits: vec![(MELEE_COMPONENT, 0, hit)],
            ..AbilityUse::default()
        },
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, Vec::new());
    let mut client = PickerClient::new(&f);
    let alice = SessionId(1);
    beside_a_fae(&mut f, &mut to_alice, &mut to_bob);
    let (ms, began) = (Duration::from_millis, client.base);
    let mut hits = Vec::new();
    let picker = bar_id(&f, PICKER);
    client.begin(&mut f, picker, 1, PICKER);
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 70)));
    for late in (100..=2500).step_by(100) {
        if late == 2000 {
            client.late = ms(2000);
            client.end(&mut f, 1);
        }
        let attacks = client
            .actions
            .attacks(tokio::time::Instant::from_std(began + ms(late)));
        for attack in attacks {
            assert_eq!(attack.ability.as_deref(), Some(prefab_key(BEAM).as_bytes()));
            assert!(
                !f.host
                    .unrun_melee(alice, attack.ability.as_deref(), attack.counter)
            );
            let ability = attack.ability.as_deref();
            hits.push((
                late,
                f.host
                    .strike(&mut f.store, alice, attack.strike, ability, Instant::now()),
            ));
        }
    }
    assert_eq!(hits, [(300, 1)]);
    assert!(!drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 40)));
    // The sword's own 0x12A list is worn while it is on the bar, its hits carry its tags to a
    // trigger, and a picker {f1 5} cools itself and the cast it plays.
    const PASSIVE: &str = "abilities/zq/passive";
    const WORN: &str = "abilities/zq/sword_worn";
    const STILL: &str = "abilities/zq/no_regen";
    const HEARS: &str = "abilities/zq/hears_tagm";
    const GAIN: &str = "abilities/zq/gain";
    const DELEGATE: &str = "abilities/zq/delegate";
    const CAST: &str = "abilities/zq/cast";
    const SWAP: &str = "abilities/zq/swap";
    const PLAIN: &str = "abilities/zq/plain_sword";
    let effect = effect_prefab;
    let still = EffectDetail::Stats(StatEffect {
        modifiers: vec![Modifier {
            stat: 5,
            op: 2,
            amount: 0.0,
            ..Modifier::read(&Default::default())
        }],
        holder_is_source: false,
    });
    let hears = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        dealt_tag: "tagm".into(),
        ..trigger(GAIN, -1, 0.0)
    });
    let gain = EffectDetail::Heal {
        heal: HealingParameters {
            energy_share: 0.01,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let swap = swaps(&[(BARE_SWORD, PLAIN)]);
    let prefabs = vec![
        effect(WORN, vec![0x1D2, 0x2C], -1.0, EffectDetail::Bare),
        effect(STILL, vec![0x110], -1.0, still),
        effect(HEARS, vec![0x12C], f32::MIN, hears),
        effect(GAIN, vec![0x1D6], f32::MIN, gain),
        effect(SWAP, vec![SWAP_COMPONENT], 1.0, swap),
    ];
    let mut cast = engine_cast(CAST);
    if let UseKind::SelfCast(own) = &mut cast.kind {
        *own = SelfCast {
            effects: vec![prefab_key(SWAP)],
            cooldown: 2.0,
            cost: 30,
            ..own.clone()
        };
    }
    let worn = |effects: Vec<&str>| ItemEffects {
        effects: effects.into_iter().map(prefab_key).collect(),
        casts: false,
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(PASSIVE),
            components: vec![ITEM_EFFECTS_USE],
            slot_type: Some(15),
            kind: UseKind::ItemEffects(worn(vec![STILL, HEARS])),
            ..AbilityUse::default()
        },
        AbilityUse {
            pick_cooldown: 5.0,
            ..bare_pick(DELEGATE, 2, 3)
        },
        AbilityUse {
            slot_type: Some(3),
            ..cast
        },
    ];
    let tweak = |content: &mut libretrv_world::WorldContent| {
        let mut uses: Vec<AbilityUse> = content.abilities.iter().cloned().collect();
        let kit: Vec<String> = uses.iter().map(|ability| ability.path.clone()).collect();
        let sword = uses.iter_mut().find(|a| a.path == prefab_key(BARE_SWORD));
        let sword = sword.unwrap();
        let plain = AbilityUse {
            path: prefab_key(PLAIN),
            ..sword.clone()
        };
        sword.components.extend([0xD4, ITEM_EFFECTS_USE]);
        sword.tags = vec!["tagm".into()];
        let hit = hit_of(DamageInfo {
            damage_type: 0,
            ..DamageInfo::DEFAULT
        });
        sword.hits = vec![(MELEE_COMPONENT, 0, hit)];
        sword.worn_list = Some(worn(vec![WORN, "abilities/zq/not_in_the_install"]));
        uses.push(plain);
        content.abilities = AbilityUses::from_uses(uses)
            .with_class("bard", kit.iter().map(String::as_str))
            .with_readiness(&content.prefabs);
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, tweak);
    let mut client = PickerClient::new(&f);
    let alice = SessionId(1);
    beside_a_fae(&mut f, &mut to_alice, &mut to_bob);
    let (ms, began) = (Duration::from_millis, client.base);
    let [picker, delegate] = [BARE_PICKER, DELEGATE].map(|path| bar_id(&f, path));
    let worn_ids = |messages: &[RawMessage]| {
        let (added, removed) = f1_patches(messages, 41);
        let on = added
            .iter()
            .filter(|(_, path, _)| *path == prefab_key(WORN));
        (on.count(), removed.len())
    };
    // The delegate plays the cast: 30 spent, both cooldowns told, W off with the sword; at 1 s
    // both are back. The cooldowns tick from a think at the start.
    f.host.think(&mut f.store, began);
    drain(&mut to_alice);
    client.begin(&mut f, delegate, 1, DELEGATE);
    client.verify(&mut f, delegate, 1, 3);
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 70)));
    let mut started = cooldowns_started(&told, 41);
    started.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        started,
        [(prefab_key(CAST), 2.0), (prefab_key(DELEGATE), 5.0)]
    );
    assert_eq!(worn_ids(&told), (0, 1), "W off");
    f.host.think(&mut f.store, began + ms(1100));
    assert_eq!(worn_ids(&drain(&mut to_alice)).0, 1, "W on");
    // The sword's swing on the fae carries `tagm`: 71 at the next tick.
    client.late = ms(1200);
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 18);
    let attack = client
        .actions
        .attacks(tokio::time::Instant::from_std(began + ms(1600)));
    let attack = attack.into_iter().next().unwrap();
    let path = attack.ability.clone().unwrap();
    assert_eq!(&path[..], BARE_SWORD.as_bytes());
    let hits = f.host.strike(
        &mut f.store,
        alice,
        attack.strike,
        Some(&path),
        Instant::now(),
    );
    assert_eq!(hits, 1);
    f.host.think(&mut f.store, began + ms(1600));
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 71)));
    client.late = ms(1600);
    client.end(&mut f, 2);
    // The delegate's begin at 3 s, the cast cooled, is cancelled at its deadline by its own 5 s;
    // at 5.1 s it plays.
    f.host.think(&mut f.store, began + ms(3000));
    client.late = ms(3000);
    client.begin(&mut f, delegate, 3, DELEGATE);
    client.verify(&mut f, delegate, 3, 3);
    f.host.think(&mut f.store, began + ms(3300));
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 3)));
    f.host.think(&mut f.store, began + ms(5100));
    client.late = ms(5100);
    client.begin(&mut f, delegate, 4, DELEGATE);
    client.verify(&mut f, delegate, 4, 3);
    assert!(drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 41)));
}

/// A player that enters is told what its fuel picker plays, and again once the picker is a new
/// entity, as a class switch makes it.
#[test]
fn fuel_pick_told_at_entry_and_renewal() {
    use libretrv_content::tables::{AbilityUse, FUEL_PICK_USE, FuelPick, UseKind, prefab_key};
    const PICKER: &str = "abilities/zq/blast";
    const BEAM: &str = "abilities/zq/eye_beam";
    let ability = |path: &str, slot, kind| AbilityUse {
        path: prefab_key(path),
        components: vec![FUEL_PICK_USE],
        slot_type: Some(slot),
        kind,
        ..AbilityUse::default()
    };
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(0.0, prefab_key(BEAM))],
        ..FuelPick::default()
    };
    let more = vec![ability(PICKER, 1, UseKind::FuelPick(pick))];
    let (mut f, mut to_alice, _to_bob) = bare_picker_kit(more, Vec::new());
    let told =
        |f: &Fixture| protocol::active_interactable(41, bar_id(f, PICKER), &prefab_key(BEAM));
    let alice = f.host.members[&SessionId(1)].account;
    f.host.leave(&mut f.store, SessionId(1));
    let (mut again, direct) = f.join(1, alice, 41);
    assert!(direct.contains(&told(&f)));
    drain(&mut to_alice);
    drain(&mut again);
    f.host.follow_fuel_picks(SessionId(1), Instant::now());
    assert!(drain(&mut again).is_empty(), "nothing new");
    let before = told(&f);
    f.host.renew(SessionId(1), 0..64);
    f.host.follow_fuel_picks(SessionId(1), Instant::now());
    let after = told(&f);
    assert_ne!(before, after);
    assert_eq!(drain(&mut again), [after]);
}
