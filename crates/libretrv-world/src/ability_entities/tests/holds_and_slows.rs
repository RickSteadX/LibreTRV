//! A hold's shots and a picked melee's slow.

use super::*;

/// The stat 8 modifiers `events` to session `to_session` add and remove.
fn cast_changes(events: &[Outgoing], to_session: u64) -> (usize, usize) {
    let changes = to(events, to_session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::StatsChanged { change, .. } => Some(change),
            _ => None,
        });
    changes.fold((0, 0), |(added, removed), change| {
        let slows = change.added.iter().filter(|(_, m)| m.stat == 8).count();
        (added + slows, removed + change.removed.len())
    })
}

/// A hold's shots play its state's keys in turn, and its f11 slows from begin to end.
#[test]
fn hold_shots_key_in_turn() {
    const COOLED: &str = "abilities/test/cooled";
    const CUT: &str = "abilities/test/cut";
    let mut bow = shooter(30.0, 1.0);
    if let UseKind::Shooter(fields) = &mut bow.kind {
        fields.cast_modifiers = vec![cast_slow()];
    }
    let (charm, keys) = worn_key("Shoot_Left", CUT);
    let cooled = AbilityUse {
        path: prefab_key(COOLED),
        slot_type: Some(9),
        ..stock(1)
    };
    let cut = CooldownChange {
        add: -1.0,
        multiply: 1.0,
        slots: vec![9],
        may_lengthen: false,
        except: Vec::new(),
    };
    let detail = EffectDetail::CooldownChange(cut);
    let prefabs = vec![
        bullet(0.25, ""),
        keys,
        effect(CUT, 0x22C, 0.0, &[], detail),
        icicle(),
    ];
    let turn = ["shoot", "shoot", "shoot", "shoot_right", "shoot_left"].map(str::to_owned);
    let mut rig = Rig::with_content(vec![bow, charm, cooled], prefabs, |mut content| {
        content.shot_keys = [(SHOOTER.to_owned(), turn.to_vec())].into_iter().collect();
        content
    });
    rig.join(1);
    rig.join(2);
    let now = rig.at(0);
    let worn = rig
        .registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    assert!(worn.is_empty(), "{worn:?}");
    let switched = rig
        .registry
        .switch_cooldowns(SessionId(1), &[prefab_key(COOLED)]);
    assert_eq!(switched.len(), 1);
    let cuts = |events: &[Outgoing]| {
        to(events, 1)
            .iter()
            .filter(|event| matches!(event, WorldEvent::CooldownChanged { .. }))
            .count()
    };
    let begin = |counter, hit| AbilityInput::Begin {
        item: 77,
        counter,
        path: SHOOTER.into(),
        hit,
    };
    let end = |counter| end(counter, SHOOTER);
    let fire = |rig: &mut Rig, counter, ms| {
        let shot = AbilityInput::Shot {
            counter,
            origin: [0.5, GROUND, 0.5],
            direction: [1.0, 0.0, 0.0],
        };
        cuts(&rig.input(1, ms, shot))
    };
    assert_eq!(
        cast_changes(&rig.input(1, 10, begin(1, ShotHit::Full)), 2),
        (1, 0)
    );
    let hold: Vec<usize> = (0..7).map(|n| fire(&mut rig, 1, 20 + n * 10)).collect();
    assert_eq!(hold, [0, 0, 0, 0, 1, 0, 0]);
    assert_eq!(cast_changes(&rig.input(1, 100, end(1)), 2), (0, 1));
    // A new begin starts again; the fifth arrives after its end.
    rig.input(1, 110, begin(2, ShotHit::Full));
    let hold: Vec<usize> = (0..4).map(|n| fire(&mut rig, 2, 120 + n * 10)).collect();
    assert_eq!(hold, [0, 0, 0, 0]);
    rig.input(1, 160, end(2));
    assert_eq!(fire(&mut rig, 2, 170), 1);
    // Bullets alone fly for a class the engine does not run: no slow.
    assert_eq!(
        cast_changes(&rig.input(1, 180, begin(3, ShotHit::DamageOnly)), 2),
        (0, 0)
    );
}

/// A picked melee's f19 slows until its end, and its key applies what is worn.
#[test]
fn picked_melee_slows_until_end() {
    const BLADE: &str = "abilities/test/blade";
    const BUFF: &str = "abilities/test/buff";
    let (charm, keys) = worn_key("VFX_burst", BUFF);
    let blade = AbilityUse {
        path: prefab_key(BLADE),
        components: vec![MELEE_COMPONENT],
        slot_type: Some(19),
        kind: UseKind::Melee(Melee {
            cast_modifiers: vec![cast_slow()],
            ..Melee::default()
        }),
        ..AbilityUse::default()
    };
    let mut rig = Rig::new(vec![blade, charm], vec![keys, bare(BUFF, 2.0)]);
    let alice = rig.join(1);
    rig.join(2);
    let begin = |counter| AbilityInput::Picked {
        item: 77,
        counter,
        path: BLADE.into(),
        hit: ShotHit::Full,
        picker: PickedBy {
            item: 55,
            path: "abilities/test/picker".into(),
            fuel: None,
        },
    };
    let told = rig.input(1, 10, begin(1));
    assert_eq!(cast_changes(&told, 2), (1, 0));
    let started = WorldEvent::InteractionStarted {
        player: alice,
        item: 55,
    };
    assert!(to(&told, 2).contains(&&started), "{told:?}");
    let end = end(1, BLADE);
    let told = rig.input(1, 20, end);
    assert_eq!(cast_changes(&told, 2), (0, 1));
    let ended = WorldEvent::InteractionEnded { player: alice };
    assert!(to(&told, 2).contains(&&ended), "{told:?}");
    rig.input(1, 30, begin(2));
    let told = rig.input(1, 40, AbilityInput::Cancel { counter: 2 });
    assert_eq!(cast_changes(&told, 2), (0, 1));
    // The key does nothing until it is worn, nor another key after.
    let key = |rig: &mut Rig, key: &str, ms| {
        let now = rig.at(ms);
        rig.registry.text_key(SessionId(1), key, now)
    };
    assert!(key(&mut rig, "VFX_burst", 50).is_empty());
    let now = rig.at(60);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    assert!(key(&mut rig, "shoot", 70).is_empty());
    let told = key(&mut rig, "vfx_burst", 80);
    let added = |event: &&WorldEvent| matches!(event, WorldEvent::EffectAdded { prefab, .. } if prefab == &prefab_key(BUFF));
    assert!(to(&told, 2).iter().any(added), "{told:?}");
}
