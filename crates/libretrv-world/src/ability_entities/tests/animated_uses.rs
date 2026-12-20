//! An animated use, a ride trigger and a polymorph past its end.

use super::*;

/// An animated use fires its state's keys from its begin, and a snare holds its begin.
#[test]
fn animated_use_fires_state_keys() {
    use libretrv_content::tables::{ANIMATED_USE, Animated, FUEL_PICK_USE, FuelDef, FuelDefs};
    use libretrv_content::tables::{FuelMode, FuelPick, INTERRUPTIBLE, MoveKeys};
    let path = |name: &str| prefab_key(&format!("abilities/test/cf2_{name}"));
    let used = |name, component, kind| AbilityUse {
        path: path(name),
        components: vec![component],
        kind,
        ..AbilityUse::default()
    };
    let tiers = vec![(0.0, path("leap"))];
    let pick = FuelPick {
        kind: 9,
        tiers,
        cooldown: 10.0,
        field_3: false,
    };
    let leap = Animated {
        state: "leap".into(),
        cooldown: 2.0,
        ..Animated::default()
    };
    let uses = vec![
        used("picker", FUEL_PICK_USE, UseKind::FuelPick(pick)),
        used("leap", ANIMATED_USE, UseKind::Animated(leap)),
    ];
    let key = TextKey {
        key: "leap".into(),
        effect: path("gain"),
    };
    let gain = EffectDetail::Fuel {
        kind: 9,
        amount: 1.0,
    };
    let snare = Prefab {
        tags: vec![Animated::NO_DODGE.into()],
        ..bare(&path("snare"), 10.0)
    };
    let keys = EffectDetail::Keys(vec![key]);
    let prefabs = vec![
        effect(&path("keys"), 0x278, -1.0, &[], keys),
        effect(&path("gain"), 0x20C, 0.0, &[], gain),
        snare,
    ];
    let keys = [(0.3, "leap"), (0.5, "other"), (0.6, INTERRUPTIBLE)];
    let clip = Clip {
        duration: 0.8,
        keys: keys.map(|(at, key)| (at, key.to_owned())).to_vec(),
        ..Clip::default()
    };
    let class = |id: &str| ClassInfo {
        id: id.into(),
        display_key: None,
        display_name: None,
        is_variant: false,
    };
    // Alice, holding K, and the mage's id.
    let fresh = || {
        let pool = FuelDef {
            max: 1.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let times = KeyTimes {
            clips: vec![clip.clone()],
        };
        let mut rig = Rig::with_content(uses.clone(), prefabs.clone(), |content| {
            let mut content = content.with_fuels(FuelDefs::from_defs([(9, pool)]));
            content.classes =
                ClassCatalog::from_classes(&[class("knight"), class("mage")]).unwrap();
            content.move_keys = MoveKeys::from_iter([(path("leap"), times)]);
            content
        });
        let alice = rig.join(1);
        rig.outside(0, |instance, now| {
            instance.apply_effect((alice, alice, None), &path("keys"), Via::Hit, now)
        });
        let mage = rig.registry.content().classes.by_key("mage").unwrap().id;
        (rig, alice, mage)
    };
    let picker = PickedBy {
        item: 1,
        path: path("picker"),
        fuel: Some(path("picker")),
    };
    let begin = |counter| AbilityInput::Picked {
        item: 2,
        counter,
        path: path("leap"),
        hit: ShotHit::Full,
        picker: picker.clone(),
    };
    let end = |counter| end(counter, &path("leap"));
    let gains = |events: &[Outgoing]| {
        let gain =
            |e: &&WorldEvent| matches!(e, WorldEvent::FuelChanged { new, .. } if *new == 1.0);
        to(events, 1).into_iter().filter(gain).count()
    };
    let cancelled = |events: &[Outgoing], counter: i64| {
        (to(events, 1).into_iter()).any(|event| {
            matches!(event, WorldEvent::InteractionCancelled { counter: c, .. } if *c == counter)
        })
    };
    let cooled = |events: &[Outgoing]| -> Vec<String> {
        let started = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } => Some(started.path.clone()),
            _ => None,
        });
        started.collect()
    };
    // Each tick from `from` to `to` ms, and the ms of each that gained.
    let ticks = |rig: &mut Rig, from: u64, to: u64| -> (Vec<Outgoing>, Vec<u64>) {
        let (mut all, mut gained) = (Vec::new(), Vec::new());
        for ms in (from..=to).step_by(40) {
            let events = rig.tick(ms);
            gained.extend((gains(&events) > 0).then_some(ms));
            all.extend(events);
        }
        (all, gained)
    };
    // In the official order: the key, then the end.
    let (mut rig, ..) = fresh();
    assert!(rig.view().content().abilities.engine_ready(&path("leap")));
    ticks(&mut rig, 40, 960);
    let begun = rig.input(1, 1_000, begin(1));
    assert_eq!(cooled(&begun), [path("picker"), path("leap")]);
    let (mut seen, gained) = ticks(&mut rig, 1_040, 1_560);
    seen.extend(rig.input(1, 1_600, end(1)));
    let (later, more) = ticks(&mut rig, 1_640, 1_960);
    assert_eq!((gained, more), (vec![1_320], vec![]));
    assert_eq!(gains(&seen) + gains(&later), 1);
    rig.input(1, 2_000, begin(2));
    let (refused, _) = ticks(&mut rig, 2_040, 2_280);
    assert!(cancelled(&refused, 2) && cooled(&refused).is_empty());
    // An end before the key.
    let (mut rig, ..) = fresh();
    rig.input(1, 1_000, begin(1));
    rig.input(1, 1_100, end(1));
    assert_eq!(ticks(&mut rig, 1_040, 1_560).1, [1_320]);
    // Snared.
    let (mut rig, alice, _) = fresh();
    rig.outside(900, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("snare"), Via::Hit, now)
    });
    let held = rig.input(1, 1_000, begin(1));
    let (after, gained) = ticks(&mut rig, 1_040, 1_560);
    assert!(cancelled(&after, 1) && gained.is_empty());
    assert!(cooled(&held).is_empty() && cooled(&after).is_empty());
    // A class switch drops the key.
    let (mut rig, _, mage) = fresh();
    rig.input(1, 1_000, begin(1));
    let switched = (rig.registry).switch_class(&mut rig.store, SessionId(1), mage);
    assert_eq!(gains(&switched.unwrap()), 0);
    assert!(ticks(&mut rig, 1_120, 1_560).1.is_empty());
}

// a ride trigger

/// A ride trigger holds its effect while its player glides from foot, and the glide's end ends it.
#[test]
fn ride_trigger_holds_effect_while_gliding() {
    use crate::abilities::Ride;
    use libretrv_content::tables::RIDE_TRIGGER_COMPONENT;
    let path = |name: &str| prefab_key(&format!("abilities/test/cf3_{name}"));
    let rides = |name, applies: &str, slot, kind| {
        let applies = Applies {
            effect: path(applies),
            by_holder: true,
            removed_at_end: true,
            ..Applies::default()
        };
        let detail = EffectDetail::RideTrigger {
            applies,
            slot,
            kind,
        };
        effect(&path(name), RIDE_TRIGGER_COMPONENT, -1.0, &[], detail)
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("t")],
        held: true,
        ends_children: true,
        delay: 2.0,
        ..ApplyEffects::default()
    });
    let charm = |name: &str, effects: &[&str]| AbilityUse {
        path: path(name),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: effects.iter().map(|name| path(name)).collect(),
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = vec![
        rides("r", "s", 13, -1),
        rides("r2", "s2", -1, 2),
        effect(&path("s"), 0x5C, -1.0, &[], list),
        bare(&path("t"), -1.0),
        bare(&path("s2"), -1.0),
    ];
    let uses = vec![charm("charm", &["r"]), charm("charm2", &["r2"])];
    let mut rig = Rig::new(uses, prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    // What Bob is told of effects on Alice: the prefab of each add, and how many ended.
    let told = |events: &[Outgoing]| {
        let (mut added, mut removed) = (Vec::new(), 0);
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectAdded { holder, prefab, .. } if *holder == alice => {
                    added.push(prefab.clone());
                }
                WorldEvent::EffectRemoved { holder, .. } if *holder == alice => removed += 1,
                _ => {}
            }
        }
        (added, removed)
    };
    let (none, t, s2) = ((vec![], 0), vec![path("t")], vec![path("s2")]);
    let ride = |slot, kind| {
        AbilityInput::Rode(Ride {
            slot,
            kind,
            ..Ride::FOOT
        })
    };
    let (glide, foot) = (ride(Some(13), Some(2)), AbilityInput::Rode(Ride::FOOT));
    let worn = vec![(1, path("charm"))];
    let worn = rig.registry.wear(SessionId(1), worn, Vec::new(), rig.at(0));
    assert_eq!(told(&worn), none);
    assert_eq!(told(&rig.input(1, 100, glide.clone())), none);
    assert_eq!(told(&ticks(&mut rig, 120, 2_080)), none);
    assert_eq!(told(&ticks(&mut rig, 2_120, 2_160)), (t.clone(), 0));
    assert_eq!(told(&rig.input(1, 3_100, foot.clone())), (vec![], 1));
    // Ended 1.5 s in, a glide never gives T; nor does one off a mount, kept at the mount's 12.
    rig.input(1, 4_000, glide.clone());
    assert_eq!(told(&ticks(&mut rig, 4_040, 5_480)), none);
    rig.input(1, 5_500, foot.clone());
    rig.input(1, 6_000, ride(Some(12), Some(0)));
    rig.input(1, 6_500, ride(Some(12), Some(2)));
    assert_eq!(told(&ticks(&mut rig, 6_540, 9_000)), none);
    rig.input(1, 9_000, foot.clone());
    // A glide, a ride off it and a glide again: one S, so one T, 2 s after the first.
    rig.input(1, 10_000, glide.clone());
    ticks(&mut rig, 10_040, 10_480);
    rig.input(1, 10_500, ride(Some(12), Some(2)));
    ticks(&mut rig, 10_540, 10_980);
    rig.input(1, 11_000, glide.clone());
    assert_eq!(told(&ticks(&mut rig, 11_040, 13_200)), (t.clone(), 0));
    // R2 worn mid-glide holds S2 at once, R's end taking S and T; a mount's kind 0 takes S2, and a
    // glide off the mount gives it back.
    let wear = |rig: &mut Rig, name: &str, ms| {
        let worn = vec![(1, path(name))];
        (rig.registry).wear(SessionId(1), worn, Vec::new(), rig.at(ms))
    };
    assert_eq!(told(&wear(&mut rig, "charm2", 13_300)), (s2.clone(), 1));
    let mounted = rig.input(1, 13_500, ride(Some(12), Some(0)));
    assert_eq!(told(&mounted), (vec![], 1));
    assert_eq!(
        told(&rig.input(1, 14_000, ride(Some(12), Some(2)))),
        (s2, 0)
    );
    // R worn mid-glide from foot holds S at once, so T comes 2 s on.
    rig.input(1, 14_500, foot);
    rig.input(1, 15_000, glide);
    assert_eq!(told(&wear(&mut rig, "charm", 15_500)), (vec![], 1));
    assert_eq!(told(&ticks(&mut rig, 15_540, 17_700)), (t, 0));
}

// a polymorph past its end

/// A polymorph past its end holds while its player is mounted or runs another item's use.
#[test]
fn polymorph_outlasts_end_while_busy() {
    use crate::abilities::Ride;
    use libretrv_content::tables::{POLYMORPH_COMPONENT, Polymorph};
    let path = |name: &str| prefab_key(&format!("abilities/test/gl4_{name}"));
    let form = Polymorph {
        animations: "zq_form.gsf".to_owned(),
        skeleton: "zq_form.skeleton.gr2".to_owned(),
        costume: "zq_form.skeleton.gr2".to_owned(),
        ..Polymorph::default()
    };
    let form = EffectDetail::Polymorph(form);
    let prefabs = vec![
        effect(&path("f"), POLYMORPH_COMPONENT, 15.0, &[], form),
        bare(&path("n"), 15.0),
        bullet(0.1, ""),
    ];
    let uses = [(0, "item"), (18, "flame")].map(|(slot, name)| AbilityUse {
        path: path(name),
        slot_type: Some(slot),
        ..shooter(30.0, 1.0)
    });
    let mut rig = Rig::new(uses.to_vec(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    let put = |rig: &mut Rig, ms| {
        for name in ["f", "n"] {
            rig.outside(ms, |instance, now| {
                instance.apply_effect((alice, alice, None), &path(name), Via::Hit, now)
            });
        }
    };
    // How many ends Bob is told on Alice, and whether she wears F.
    let ended = |events: &[Outgoing]| {
        let ends = to(events, 2).into_iter();
        ends.filter(|e| matches!(e, WorldEvent::EffectRemoved { holder, .. } if *holder == alice))
            .count()
    };
    let formed = |rig: &Rig| rig.registry.polymorph(SessionId(1)).is_some();
    let rode = |slot, kind, mounted| {
        let (slot, kind) = (Some(slot), Some(kind));
        AbilityInput::Rode(Ride {
            slot,
            kind,
            mounted,
        })
    };
    put(&mut rig, 0);
    rig.input(1, 1_000, rode(12, 0, true));
    assert_eq!(ended(&ticks(&mut rig, 40, 16_000)), 1);
    assert!(formed(&rig));
    assert_eq!(ended(&ticks(&mut rig, 16_040, 20_000)), 0);
    rig.input(1, 20_000, AbilityInput::Rode(Ride::FOOT));
    assert_eq!((ended(&rig.tick(20_040)), formed(&rig)), (1, false));
    // A use: of slot type 0 it holds F, of 18 not; nor does a glide from foot not mounted.
    let begin = |name: &str, counter| begin(7, counter, &path(name));
    let end = |name: &str, counter| end(counter, &path(name));
    put(&mut rig, 30_000);
    rig.input(1, 44_000, begin("item", 1));
    assert_eq!(ended(&ticks(&mut rig, 30_040, 48_000)), 1);
    rig.input(1, 48_000, end("item", 1));
    assert_eq!((ended(&rig.tick(48_040)), formed(&rig)), (1, false));
    put(&mut rig, 60_000);
    rig.input(1, 74_000, begin("flame", 2));
    assert_eq!(ended(&ticks(&mut rig, 60_040, 76_000)), 2);
    rig.input(1, 76_000, end("flame", 2));
    put(&mut rig, 90_000);
    rig.input(1, 104_000, rode(13, 2, false));
    assert_eq!(
        (ended(&ticks(&mut rig, 90_040, 106_000)), formed(&rig)),
        (2, false)
    );
}
