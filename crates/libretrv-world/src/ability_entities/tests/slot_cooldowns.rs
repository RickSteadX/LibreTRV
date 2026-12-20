//! Slot cooldowns, immunities and the respawn's protection, and a stat transmutation.

use super::*;

/// A slot cooldown starts the bar's items, and an immunity or a respawn keeps hits off.
#[test]
fn cooldown_and_immunity_block_hits() {
    const SHELTER: &str = "abilities/test/shelter";
    let protection = &Data::builtin().tuning().combat.respawn_protection;
    let [flare, spark, slow] = ["flare", "spark", "slow"].map(|n| prefab_key(&format!("zq/{n}")));
    let item = |path: &str, slot, tags: Vec<String>| AbilityUse {
        path: path.to_owned(),
        slot_type: Some(slot),
        tags,
        ..item_burst(SHELTER)
    };
    let uses = vec![
        item(&flare, 1, vec!["silentcooldown".into()]),
        item(&spark, 2, Vec::new()),
        item(&slow, 3, Vec::new()),
    ];
    let starts = |seconds, slots: Vec<i64>| {
        EffectDetail::SlotCooldown(libretrv_content::tables::SlotCooldown { seconds, slots })
    };
    let immune = EffectDetail::Immunity { bits: 1 };
    let blow = |path, flat| {
        let (start, end, tick) = (hit(flat, ""), hit(0, ""), hit(0, ""));
        let damage = DamageOverTime {
            start,
            end,
            tick,
            ..over_time()
        };
        effect(
            path,
            0x138,
            0.1,
            &[],
            EffectDetail::Damage(Box::new(damage)),
        )
    };
    let prefabs = vec![
        effect("zq/one", 0x322, 0.0, &[], starts(1.5, vec![1])),
        effect("zq/all", 0x322, 0.0, &[], starts(2.0, Vec::new())),
        effect(SHELTER, 0x17A, 1.0, &[], immune.clone()),
        effect(protection, 0x17A, 3.0, &[], immune),
        blow("zq/blow", 50),
        blow("zq/lethal", 10_000_000),
    ];
    let mut rig = Rig::new(uses, prefabs);
    let alice = rig.join(1);
    rig.join(2);
    // A mob that stands still, far from her spawn.
    let mob = rig.mob_at(still_mob(), 60.5, 60.5);
    let bar = vec![flare.clone(), spark.clone(), slow.clone()];
    rig.registry.wear(SessionId(1), Vec::new(), bar, rig.at(0));
    fn cooldowns(rig: &mut Rig) -> &mut crate::cooldowns::Cooldowns {
        rig.registry
            .player_mut(SessionId(1))
            .unwrap()
            .cooldowns_mut()
    }
    cooldowns(&mut rig).start(&slow, 10.0, "", "", 1, false);
    let apply = |rig: &mut Rig, path: &str, caster, ms| {
        let who = (alice, caster, None);
        rig.outside(ms, |instance, now| {
            instance.apply_effect(who, path, Via::Applier, now)
        })
    };
    let started = |events: &[Outgoing]| -> Vec<(String, f64, String)> {
        let told = to(events, 1).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::CooldownStarted { started: s, .. } => Some((
                s.path.clone(),
                s.cooldown.remaining,
                s.cooldown.sound.clone(),
            )),
            _ => None,
        })
        .collect()
    };
    assert_eq!(
        started(&apply(&mut rig, "zq/one", alice, 100)),
        [(flare.clone(), 1.5, String::new())]
    );
    let sound = crate::cooldowns::START_SOUND.to_owned();
    assert_eq!(
        started(&apply(&mut rig, "zq/all", alice, 200)),
        [(spark, 2.0, sound)]
    );
    assert_eq!(cooldowns(&mut rig).remaining(&slow), 10.0);
    let begin = begin(9_101, 1, &flare);
    assert!(rig.input(1, 1_000, begin).is_empty());
    let ticks = (1..=10).flat_map(|k| rig.tick(1_000 + 40 * k));
    let refused = |out: &Outgoing| matches!(out.event, WorldEvent::InteractionCancelled { .. });
    assert_eq!(ticks.filter(refused).count(), 1);
    let hurt = |events: &[Outgoing]| {
        (to(events, 1).into_iter()).any(|event| {
            matches!(event, WorldEvent::PlayerHurt { victim, attacker, .. }
                if *victim == alice && *attacker == mob)
        })
    };
    apply(&mut rig, SHELTER, alice, 2_000);
    assert!(!hurt(&apply(&mut rig, "zq/blow", mob, 2_500)));
    rig.tick(3_040);
    assert!(hurt(&apply(&mut rig, "zq/blow", mob, 3_100)));
    // Saved, then killed a hit window on; respawned once allowed.
    apply(&mut rig, "zq/lethal", mob, 4_000);
    rig.tick(4_200);
    apply(&mut rig, "zq/lethal", mob, 4_400);
    rig.tick(7_440);
    let back = rig.registry.respawn(SessionId(1), rig.at(7_500)).unwrap();
    let protected = (to(&back, 1).into_iter()).any(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == alice && prefab == protection)
    });
    assert!(protected, "{back:?}");
    assert!(!hurt(&apply(&mut rig, "zq/blow", mob, 8_500)));
    rig.tick(10_540);
    assert!(hurt(&apply(&mut rig, "zq/blow", mob, 11_000)));
}

// a stat transmutation

/// A stat transmutation moves its weapon's stat untold and follows the weapon.
#[test]
fn stat_transmutation_follows_the_weapon() {
    use crate::inventory::{class_slot, global_slot};
    use crate::stats::op;
    use crate::{ContainerKind, ItemStack};
    use libretrv_content::tables::{
        Equip, ItemCatalog, ItemDef, Transmutation, Transmute, item_type, slot_type,
    };
    const CONVERSION: &str = "zq/conversion";
    const COPY: &str = "zq/copy";
    let gear = |path: &str, kind: i64, slot: i64, amount: f32| ItemDef {
        category: "Equipment".into(),
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: vec![modifier(PHYSICAL_DAMAGE as i64, op::ADD, amount, "")],
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let melee = item_type::WEAPON_MELEE;
    let items = ItemCatalog::from_items(vec![
        gear("zq/fist", melee, slot_type::WEAPON, 100.0),
        gear("zq/small_fist", melee, slot_type::WEAPON, 40.0),
        gear("zq/hat", item_type::HAT, slot_type::HAT, 10.0),
    ]);
    let wields = ClassGear {
        item_types: vec![melee],
        ..ClassGear::default()
    };
    let converts = |mode| {
        EffectDetail::Transmute(Transmute {
            slot_type: slot_type::WEAPON,
            entries: vec![Transmutation {
                to: SPELL_DAMAGE as i64,
                from: PHYSICAL_DAMAGE as i64,
                mode,
            }],
        })
    };
    let prefabs = vec![
        effect(CONVERSION, 0x3E6, 1.0, &[], converts(0)),
        effect(COPY, 0x3E6, -1.0, &[], converts(1)),
    ];
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| {
        let gear = BTreeMap::from([("knight".to_owned(), wields)]);
        content.with_items(items).with_class_gear(gear)
    });
    let class = rig.registry.content().classes.default_class().unwrap();
    let block = rig.registry.class_block(class);
    let worn = |slot| class_slot(block, slot).unwrap();
    let starter = vec![
        (
            ContainerKind::Class,
            worn(slot_type::WEAPON),
            ItemStack::new("zq/fist", 1),
        ),
        (
            ContainerKind::Class,
            worn(slot_type::HAT),
            ItemStack::new("zq/hat", 1),
        ),
        (
            ContainerKind::Adventure,
            0,
            ItemStack::new("zq/small_fist", 1),
        ),
    ];
    let alice = rig.join_seeded(1, |seed| seed.with_starter_items(starter));
    let sheet = |rig: &Rig| {
        let stats = rig.registry.stats(SessionId(1)).unwrap();
        (stats.value(PHYSICAL_DAMAGE), stats.value(SPELL_DAMAGE))
    };
    let restated = |events: &[Outgoing]| {
        (events.iter()).any(|out| {
            matches!(&out.event, WorldEvent::StatsChanged { change, .. }
                if change.added.iter().any(|(_, m)| m.stat == SPELL_DAMAGE as i64))
                || matches!(out.event, WorldEvent::EffectStatsChanged { .. })
        })
    };
    assert_eq!(sheet(&rig), (110.0, 0.0));
    let apply = |rig: &mut Rig, path: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((alice, alice, None), path, Via::Applier, now)
        })
    };
    let added = apply(&mut rig, CONVERSION, 100);
    let told = (to(&added, 1).into_iter()).any(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == alice && prefab == CONVERSION)
    });
    assert!(told && !restated(&added), "{added:?}");
    assert_eq!(sheet(&rig), (10.0, 100.0));
    let bag = global_slot(ContainerKind::Adventure, 0).unwrap();
    let swapped = rig.registry.equip(SessionId(1), bag).unwrap();
    assert!(!restated(&swapped), "{swapped:?}");
    assert_eq!(sheet(&rig), (10.0, 40.0));
    let weapon = global_slot(ContainerKind::Class, worn(slot_type::WEAPON)).unwrap();
    rig.registry.unequip(SessionId(1), weapon).unwrap();
    assert_eq!(sheet(&rig), (10.0, 0.0));
    rig.registry.equip(SessionId(1), weapon).unwrap();
    assert_eq!(sheet(&rig), (10.0, 40.0));
    let ended = rig.tick(1_200);
    assert!(!restated(&ended), "{ended:?}");
    assert_eq!(sheet(&rig), (50.0, 0.0));
    apply(&mut rig, COPY, 1_300);
    assert_eq!(sheet(&rig), (50.0, 40.0));
}
