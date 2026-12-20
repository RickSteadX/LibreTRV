//! Boss modifications.

use super::*;

/// A world boss's seed of zone level `level`: the wight king's, tagged `affixes`.
fn affixed_boss(content: &WorldContent, level: u8) -> MobSeed {
    use libretrv_world::mobs::MobRole;
    let wight = content.data.by_prefab("npc/biped_wight_king_boss").unwrap();
    let mut seed = content.mob_seed(wight, level, MobRole::WorldBoss);
    seed.tags.insert(0, "affixes".to_owned());
    seed
}

/// A boss draws distinct mods until their entries reach its level's count. That is one at level
/// 6 (two for a lone tank or speedy) and three or four at 12. It never draws a tank with a
/// speedy. A `noaffix` prefab's (the moray's) draws none.
#[test]
fn boss_draws_level_mod_count() {
    use libretrv_world::mobs::affixes::draw;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let (mods, layers) = (content.data.mob_tiers().mods(), content.data.spawn_layers());
    for (level, count) in [(6, 1), (12, 3)] {
        let seed = affixed_boss(&content, level);
        let mut seen = std::collections::BTreeSet::new();
        for key in 0..400 {
            let drawn = draw(
                mods,
                &content.prefabs,
                &seed,
                layers.affix_count(level),
                key,
            );
            let names: Vec<&str> = drawn.iter().map(|(_, row)| row.name.as_str()).collect();
            let counts: Vec<usize> = drawn.iter().map(|(_, row)| row.counts()).collect();
            let entries: usize = counts.iter().sum();
            let before = entries - counts.last().unwrap();
            assert!(
                before < count && (count..=count + 1).contains(&entries),
                "{names:?}"
            );
            let lone = names == ["tank"] || names == ["speedy"];
            assert!(count > 1 || (entries == 2) == lone, "{names:?}");
            assert!(
                !(names.contains(&"tank") && names.contains(&"speedy")),
                "{names:?}"
            );
            let distinct: std::collections::BTreeSet<&str> = names.iter().copied().collect();
            assert_eq!(distinct.len(), names.len(), "{names:?}");
            seen.extend(names);
        }
        assert!(seen.len() >= 15, "level {level}: {seen:?}");
    }
    let mut moray = affixed_boss(&content, 12);
    let mut prefab = (**moray.prefab.as_ref().unwrap()).clone();
    prefab.tags.push("noaffix".to_owned());
    moray.prefab = Some(Arc::new(prefab));
    assert!(draw(mods, &content.prefabs, &moray, 3, 7).is_empty());

    players(&mut t, None, ["Alice"], Some(1e12));
    put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
    let now = Instant::now();
    let seed = affixed_boss(&content, 12);
    let born = t
        .registry
        .spawn_mobs(SessionId(1), seed.clone(), 1, now)
        .unwrap();
    let boss = &born.mobs[0];
    assert!(boss.affixes.len() >= 3, "{:?}", boss.affixes);
    assert_eq!(boss.scale, seed.scale * 1.5);
    assert!(boss.affixes.iter().all(|entry| entry.effect > boss.ability));
    let told = to(&born.events, 1);
    let spawned = told.iter().find_map(|event| match event {
        WorldEvent::MobSpawned(view) if view.entity == boss.entity => Some(view),
        _ => None,
    });
    assert_eq!(spawned.map(|view| &view.affixes), Some(&boss.affixes));
    let on_it = |event: &WorldEvent| matches!(event, WorldEvent::EffectAdded { holder, .. } if *holder == boss.entity);
    assert!(!told.iter().any(on_it), "{told:?}");
    let plain = t
        .registry
        .spawn_mobs(SessionId(1), moray.clone(), 1, now)
        .unwrap();
    let plain = &plain.mobs[0];
    assert_eq!((plain.affixes.len(), plain.scale), (0, moray.scale));
}

/// A Spiders boss casts a period after it takes Alice, plus a tick, then a period apart: three
/// brown spiders a cast. Its `spawn_spiders` goes out on it in the cast's frame and is gone two
/// ticks on, as on the official server.
#[test]
fn spider_boss_casts_after_period() {
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let [alice] = players(&mut t, None, ["Alice"], Some(1e12));
    put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
    let mut seed = affixed_boss(&content, 12);
    seed.affix = Some("spiders".to_owned());
    let start = Instant::now();
    let boss = spawn_one(&mut t, seed, start);
    let [x, y, z] = boss.position;
    put(&mut t, 1, [x + 3.0, y, z], [0.0; 3]);
    let (mut chased, mut spiders, mut told, mut gone) = (None, Vec::new(), Vec::new(), Vec::new());
    for step in 1..=450 {
        let at = start + TICK * step;
        for event in to(&t.registry.tick(at), 1) {
            match event {
                WorldEvent::MobState {
                    mob,
                    state: MobState::Chase { target },
                } if mob == boss.entity && target == alice => {
                    chased.get_or_insert(step);
                }
                WorldEvent::MobSpawned(view) if view.kind == "affix_spider_brown" => {
                    spiders.push(step)
                }
                WorldEvent::EffectAdded {
                    holder,
                    prefab,
                    effect,
                    ..
                } if holder == boss.entity && prefab.ends_with("spawn_spiders") => {
                    told.push((step, effect))
                }
                WorldEvent::EffectRemoved { holder, effect, .. } if holder == boss.entity => {
                    gone.push((step, effect))
                }
                _ => {}
            }
        }
    }
    let chased = chased.expect("it took Alice");
    let period = (Duration::from_secs(8).as_millis() / TICK.as_millis()) as u32;
    let first = chased + period + 1;
    assert_eq!(spiders, [[first; 3], [first + period + 1; 3]].concat());
    let casts: Vec<u32> = told.iter().map(|(step, _)| *step).collect();
    assert_eq!(casts, [first, first + period + 1]);
    for (step, effect) in told {
        let removed = gone.iter().find(|(_, gone)| *gone == effect);
        assert_eq!(removed.map(|(at, _)| at - step), Some(2), "{gone:?}");
    }
}

/// The same count in another adventure world: a level 12 world boss born in the Sky Realm
/// (on flat ground) draws its three entries or more.
#[test]
fn sky_realm_boss_same_count() {
    use libretrv_store::WorldKind;
    use libretrv_world::{WorldFactory, WorldSpec};
    let Some(content) = installed() else {
        return;
    };
    let content = Arc::new(WorldContent::from_install(&content, "en").unwrap());
    let flat = crate::common::flat_worlds(&content.blocks);
    let factory = Box::new(move |spec: &WorldSpec<'_>| {
        let kind = WorldKind::Adventure;
        flat.setup(&WorldSpec { kind, ..*spec })
    });
    let store = libretrv_store::Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), factory);
    let world = t.registry.sky_world(&mut t.store, 0, 0x5eed).unwrap();
    players(&mut t, Some(world), ["Alice"], Some(1e12));
    let now = Instant::now();
    for _ in 0..8 {
        let born = t
            .registry
            .spawn_mobs(SessionId(1), affixed_boss(&content, 12), 1, now);
        let boss = born.unwrap().mobs.remove(0);
        assert!(boss.affixes.len() >= 3, "{:?}", boss.affixes);
    }
}
