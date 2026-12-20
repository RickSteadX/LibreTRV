//! Final Fairy, the stun and the familiar.

use super::*;

const STUN_TAG: &str = "test_stun";

const ON_DEALT: &str = "abilities/test/on_dealt";
const ON_SAVE: &str = "abilities/test/on_save";
const PAYLOAD: &str = "abilities/test/payload";

const HIDE: &str = "abilities/test/hide";
const FAIRY: &str = "abilities/test/fairy";
const FAIRY_NPC: &str = "abilities/test/fairy_npc";

/// Whether a shot of `bullet`, with `also`, stuns a mob 1.5 blocks off through a worn trigger of a
/// hit tagged [`STUN_TAG`].
fn stuns(mut bullet: Prefab, also: Prefab) -> bool {
    let (charm, on_dealt) = worn_trigger(ON_DEALT, STUN, |heard| {
        (heard.on_dealt, heard.on_holder) = (true, false);
        heard.dealt_tag = STUN_TAG.to_owned();
    });
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    bullet.path = prefab_key(BULLET);
    let prefabs = vec![
        bullet,
        also,
        on_dealt,
        effect(STUN, 0x1E4, 1.0, &[], stun),
        Prefab {
            path: prefab_key(BLAST),
            ..impact(0.1, None)
        },
    ];
    let mut rig = Rig::new(vec![piercer(7.0, 9.0), charm], prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(testmob(), 1.5, 0.5);
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    to(&ticks(&mut rig, 40, 400), 1).into_iter().any(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == mob && *prefab == prefab_key(STUN))
    })
}

/// A hit of a 0x22A with the tag and an aura's 0x138 with it can each stun; neither without it.
#[test]
fn worn_trigger_stuns_tagged_hits() {
    let tagged = |mut prefab: Prefab, tag: bool| {
        prefab.tags = if tag {
            vec![STUN_TAG.to_owned()]
        } else {
            Vec::new()
        };
        prefab
    };
    let plain = || returner(10.0, hit(100, ""), no_damage(0));
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let entry = || {
        let detail = EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(100, ""),
            end: none.clone(),
            tick: none.clone(),
            interval: 0.5,
            ..over_time()
        }));
        effect(ENTRY, 0x138, 0.5, &[], detail)
    };
    assert!(stuns(tagged(plain(), true), Prefab::default()));
    assert!(!stuns(tagged(plain(), false), Prefab::default()));
    assert!(stuns(aura_bullet(), tagged(entry(), true)));
    assert!(!stuns(aura_bullet(), tagged(entry(), false)));
}

/// A rig of a charm whose 0x12C fires at a save and a familiar for slot type 28, Alice and Bob in a
/// PvP world.
fn fairy_rig() -> (Rig, EntityId, EntityId) {
    let (charm, on_save) = worn_trigger(ON_SAVE, PAYLOAD, |heard| {
        (heard.on_saved, heard.cooldown) = (true, 20.0);
    });
    let payload = EffectDetail::Apply(ApplyEffects {
        effects: [SHIELD, CURE, HIDE].map(prefab_key).to_vec(),
        ..ApplyEffects::default()
    });
    let cure = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.5,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let hide = EffectDetail::SlotHide(SlotHide {
        slot: 28,
        reason: 1,
        hides: true,
    });
    let prefabs = vec![
        on_save,
        effect(PAYLOAD, 0x5C, f32::MIN, &[], payload),
        effect(SHIELD, 0x1D2, 5.0, &[], EffectDetail::Bare),
        effect(CURE, 0x1D6, f32::MIN, &[], cure),
        effect(HIDE, 0x298, 2.0, &[], hide),
    ];
    let fairy = AbilityUse {
        path: prefab_key(FAIRY),
        components: vec![0x9A],
        slot_type: Some(28),
        kind: UseKind::Other(0x9A),
        familiar: Some(prefab_key(FAIRY_NPC)),
        ..AbilityUse::default()
    };
    let mut rig = Rig::new(vec![charm, fairy], prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    pvp(&mut rig.registry, &mut rig.store, rig.world);
    (rig, alice, bob)
}

/// Final Fairy, made up: a save on a wearer brings its payload; another inside its cooldown saves
/// alone; a save on one who wears nothing brings nothing.
#[test]
fn death_save_once_per_cooldown() {
    let (mut rig, alice, bob) = fairy_rig();
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    let share = |rig: &Rig, session| {
        let health = rig.registry.player_health(SessionId(session)).unwrap();
        health.now / health.max
    };
    let hidden = |events: &[Outgoing]| -> Vec<i64> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::SlotHidden {
                player,
                slot: 28,
                mask,
            } if *player == alice => Some(*mask),
            _ => None,
        })
        .collect()
    };
    let (events, adds) = lethal_blow(&mut rig, 2, alice, 10);
    assert_eq!(adds, [SHIELD, CURE, HIDE].map(prefab_key), "{events:?}");
    assert!(share(&rig, 1) >= 0.5, "the heal");
    assert_eq!(hidden(&events), [1]);
    // From half health, saved again inside 20 s: 1 health and nothing more.
    let (again, adds) = lethal_blow(&mut rig, 2, alice, 1_000);
    assert!(adds.is_empty(), "{again:?}");
    assert!((0.0..0.5).contains(&share(&rig, 1)) && share(&rig, 1) > 0.0);
    // The hide ends with its life, and its flags go.
    assert_eq!(hidden(&ticks(&mut rig, 2_000, 2_200)), [0]);
    // Bob wears nothing: saved, and no payload.
    let (saved, adds) = lethal_blow(&mut rig, 1, bob, 2_300);
    assert!(adds.is_empty(), "{saved:?}");
    assert!(share(&rig, 2) > 0.0);
}

/// A familiar follows beside a pet, goes for a hide and comes back, and goes off the bar.
#[test]
fn familiar_follows_and_hides() {
    let (mut rig, alice, _) = fairy_rig();
    let spawned = |events: &[Outgoing]| -> Vec<EntityId> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::AllySpawned(view) if view.npc == prefab_key(FAIRY_NPC) => Some(view.ally),
            _ => None,
        })
        .collect()
    };
    let gone = |events: &[Outgoing]| -> Vec<EntityId> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::AllyGone { ally, .. } => Some(*ally),
            _ => None,
        })
        .collect()
    };
    let worn = vec![(2, prefab_key(FAIRY))];
    rig.registry.wear(SessionId(1), worn, Vec::new(), rig.at(0));
    let [fairy] = spawned(&rig.tick(40))[..] else {
        panic!("one familiar");
    };
    assert!(spawned(&rig.tick(80)).is_empty());
    // A pet stands beside it, and a newcomer is shown both; its player walks off, and both go.
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (pet, _) = rig
        .registry
        .set_ally(SessionId(1), npc, rig.at(100))
        .unwrap();
    let pet = pet.unwrap();
    let shown = rig.registry.show_allies(SessionId(2), rig.at(100)).unwrap();
    assert_eq!((spawned(&shown), shown.len()), (vec![fairy], 2));
    rig.place(1, 15.5, 0.5);
    let moved = rig.tick(140);
    let set_off = |who: EntityId| {
        let told = to(&moved, 2);
        told.iter()
            .any(|event| matches!(event, WorldEvent::AllyMoved { ally, .. } if *ally == who))
    };
    assert!(set_off(fairy) && set_off(pet), "{moved:?}");
    // The hide takes it away, not the pet, and its end brings a new one.
    rig.outside(200, |instance, now| {
        instance.apply_effect((alice, alice, None), HIDE, Via::Applier, now)
    });
    assert_eq!(gone(&rig.tick(240)), [fairy]);
    let back = ticks(&mut rig, 280, 2_400);
    let [fairy] = spawned(&back)[..] else {
        panic!("it came back: {back:?}");
    };
    assert!(gone(&back).is_empty());
    // A leave takes both; back and off the bar it goes.
    let left = rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert_eq!(gone(&left.events), [pet, fairy]);
    rig.join(1);
    let worn = vec![(2, prefab_key(FAIRY))];
    rig.registry
        .wear(SessionId(1), worn, Vec::new(), rig.at(2_500));
    let [fairy] = spawned(&rig.tick(2_540))[..] else {
        panic!("one familiar");
    };
    rig.registry
        .wear(SessionId(1), Vec::new(), Vec::new(), rig.at(2_600));
    assert_eq!(gone(&rig.tick(2_640)), [fairy]);
}
