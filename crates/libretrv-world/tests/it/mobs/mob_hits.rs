//! What a mob's hit reaches.

use super::*;

/// The fae of [`landed_content`].
const LANDED_FAE: &str = "npc/fae_shadow_mwarrior";

/// A roster `meleeBasic` fae's one sequence of `ability`, with `more` of what its chain reaches
/// and the fae's `keys`: of no swing read, a strong melee move trvd lands itself (a trex's stun),
/// or a bomb ([`bomb_content`]). The fixture content with its kind.
fn landed_content(
    ability: libretrv_content::tables::Prefab,
    more: Vec<libretrv_content::tables::Prefab>,
    keys: libretrv_content::tables::CreatureKeys,
) -> Arc<WorldContent> {
    use libretrv_content::tables::{
        Behaviour, BlockAttacks, CreatureShots, CreatureSwings, Prefab, Prefabs, Sequence,
    };
    const FAE: &str = LANDED_FAE;
    let mut stats = vec![0.0; 47];
    (stats[11], stats[12], stats[24]) = (1.0, 1.0, 1.0);
    let creature = Prefab {
        path: FAE.into(),
        kind: libretrv_world::mobs::CREATURE_KIND,
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            ..Behaviour::DEFAULT
        }),
        sequences: vec![Sequence {
            abilities: vec![ability.path.clone()],
            weight: 1,
            condition: None,
        }],
        action_time: Some(1.3),
        search: Some(14.0),
        stats: Some(stats),
        ..Prefab::default()
    };
    let prefabs = Prefabs::from_prefabs([creature.clone(), ability].into_iter().chain(more));
    let mut content = Arc::unwrap_or_clone(crate::common::content()).with_prefabs(prefabs.clone());
    let (id, mob) = (content.data.roster())
        .find(|(_, mob)| mob.prefab == FAE)
        .unwrap();
    let tables = (
        BlockAttacks::default(),
        CreatureSwings::default(),
        CreatureShots::default(),
    );
    let tables = (&tables.0, &tables.1, &keys, &tables.2);
    let kind = libretrv_world::MobKind::of(mob, &creature, &prefabs, tables, &content.data);
    content.mob_kinds.insert(id, kind);
    content.keys = keys;
    Arc::new(content)
}

/// [`landed_content`] of a bomb as a roster's (the install, the mushroom bomb's). It is thrown
/// by its own 0x72 at 30 under -36, aimed by its `Throw` gate of no spawner. It slows its
/// thrower to 0.5 from its begin to its throw, its state's `throw` at 0.4 s from its `VFX_spawn`
/// bone. The bomb lands nothing and bursts on what it meets, here in a blast of 2 blocks (made
/// up).
fn bomb_content() -> Arc<WorldContent> {
    use libretrv_content::tables::{
        BRAIN_USE_COMPONENT, BrainThrow, Clip, CreatureKeys, Explosion, KeyTimes, MeleeShape,
        Prefab, Projectile, Spawner, SwingSample, THROW_BONE, THROW_EVENTS, Thrower,
    };
    const BOMB: &str = "abilities/test/n9_bomb_projectile";
    const BLAST: &str = "abilities/test/n9_bomb_explosion";
    let thrower = Thrower {
        bullet: BOMB.into(),
        speed: 30.0,
        gravity: -36.0,
        consumes: false,
        slow: 0.5,
        cost: 0.0,
        predicted: true,
        cooldown: 0.0,
        fuel: 0.0,
        field_22: false,
        masks: [Vec::new(), Vec::new()],
        charges: 1,
        charge: None,
    };
    let throw = Prefab {
        path: "abilities/test/n9_bomb".into(),
        components: vec![0x72, BRAIN_USE_COMPONENT],
        brain_use: Some("Throw".into()),
        throws: Some(String::new()),
        thrower: Some(Box::new(BrainThrow {
            thrower,
            state: "throw_begin".into(),
            unknown: false,
            lead: 1.0,
            arc: 0,
        })),
        ..Prefab::default()
    };
    let mut projectile = Projectile::default();
    (projectile.group, projectile.mask) = (64, 1039);
    projectile.impact_at_contact = true;
    projectile.hit.hit.damage_type = -1;
    let mut hit = projectile.hit.clone();
    (hit.hit.flat, hit.hit.damage_type) = (15, 0);
    let bomb = Prefab {
        path: BOMB.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(projectile)),
        spawner: Some(Box::new(Spawner {
            prefab: BLAST.into(),
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    let blast = Prefab {
        path: BLAST.into(),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(Explosion {
            hit,
            shape: Some(MeleeShape::Sphere { radius: 2.0 }),
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        })),
        ..Prefab::default()
    };
    let clip = Clip {
        duration: 1.0,
        keys: [(0.4, THROW_EVENTS[0]), (0.77, THROW_EVENTS[1])]
            .map(|(at, key)| (at, key.to_owned()))
            .into(),
        ..Clip::default()
    };
    let state = (
        (LANDED_FAE.to_owned(), "throw_begin".to_owned()),
        KeyTimes { clips: vec![clip] },
    );
    let bone = SwingSample {
        time: 0.0,
        position: [0.0, 1.5, 0.0],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let keys: CreatureKeys = [state].into_iter().collect();
    let keys = keys.with_rest(LANDED_FAE, THROW_BONE, bone);
    landed_content(throw, vec![bomb, blast], keys)
}

/// A mob under a one-block roof never hits Alice standing on it. Neither its plain swing nor a
/// move it lands itself hits her (its draw and landing reach only a body overlapping its
/// height on the ground plane). Nor does a bomb it throws, whose `Throw` gate finds no lob
/// through the roof by its own 0x72 (`FUN_140702450`). Level with it and in reach, each still
/// hits.
#[test]
fn roof_blocks_mob_hits() {
    use libretrv_content::tables::Prefab;
    use libretrv_world::mobs::MobRole;
    let stun = Prefab {
        path: "abilities/test/n8_stun".into(),
        ..Prefab::default()
    };
    let stun = landed_content(stun, Vec::new(), Default::default());
    let bomb = bomb_content();
    let roster = |content: &Arc<WorldContent>| {
        let kind = content.data.by_prefab("npc/fae_shadow_mwarrior").unwrap();
        (
            Arc::clone(content),
            content.mob_seed(kind, 1, MobRole::Normal),
        )
    };
    let mobs = [
        ("plain", (crate::common::content(), fae())),
        ("stun", roster(&stun)),
        ("bomb", roster(&bomb)),
    ];
    let stone = crate::common::STONE;
    for (name, (content, seed)) in mobs {
        // Walled in two high, the roof over its cell and the walls, Alice on the roof over it.
        let mut roofed = Ml4::born(Arc::clone(&content), 0, seed.clone());
        let around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| [dx, dz]));
        let cells = around.flat_map(|[dx, dz]| {
            let walls = [[dx, 0, dz], [dx, 1, dz]].into_iter();
            walls
                .filter(move |_| [dx, dz] != [0, 0])
                .chain([[dx, 2, dz]])
        });
        roofed.lay(&cells.collect::<Vec<_>>(), stone);
        roofed.alice_at(0, 3);
        let told = roofed.told_within(8_000);
        assert!(
            !told.iter().any(|(_, what)| *what == "hit"),
            "{name}: {told:?}"
        );
        // Beside it on open ground.
        let mut level = Ml4::born(content, 0, seed);
        level.alice_at(1, 0);
        let told = level.told_within(8_000);
        assert!(
            told.iter().any(|(_, what)| *what == "hit"),
            "{name}: {told:?}"
        );
    }
}

/// A roster bomb thrower's bomb runs on the engine (`FUN_1407a9b70`). At its state's `throw`
/// it flies from its throw bone. Its thrower is slowed to 0.5 under `thrown` from its use to
/// the throw (`FUN_1407aab30`). It lands by Alice, the player it was thrown at, and its blast
/// hurts her, never Bob 5 blocks from her.
#[test]
fn bomb_thrower_hurts_at_landing() {
    use libretrv_world::mobs::MobRole;
    let content = bomb_content();
    let mut t = stage(&content);
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let [alice, bob] = players(&mut t, Some(world), ["Alice", "Bob"], Some(1e9));
    let kind = content.data.by_prefab(LANDED_FAE).unwrap();
    let start = Instant::now();
    let born = spawn_one(&mut t, content.mob_seed(kind, 1, MobRole::Normal), start);
    let (fae, [x, y, z]) = (born.entity, born.position);
    let her = [x + 6.0, y, z];
    put(&mut t, 1, her, [0.0; 3]);
    put(&mut t, 2, [x + 6.0, y, z + 5.0], [0.0; 3]);
    let (mut now, mut told, mut bombs, mut slows) = (start, Vec::new(), Vec::new(), Vec::new());
    while now - start < Duration::from_secs(6) {
        now += TICK;
        let events = t.registry.tick(now);
        let ms = (now - start).as_millis();
        for event in to(&events, 1) {
            let what = match event {
                WorldEvent::MobAttack { mob, .. } if mob == fae => "use".to_owned(),
                WorldEvent::MobSheetChanged { mob, change } if mob == fae => {
                    let thrown = change
                        .added
                        .iter()
                        .filter(|(_, e)| e.modifier.label == "thrown");
                    for (key, entry) in thrown {
                        told.push((ms, format!("slow {}", entry.modifier.amount)));
                        slows.push(*key);
                    }
                    let removed = change.removed.iter().filter(|key| slows.contains(key));
                    told.extend(removed.map(|_| (ms, "unslowed".to_owned())));
                    continue;
                }
                WorldEvent::BulletFired {
                    bullet,
                    owner,
                    prefab,
                    ..
                } if owner == fae => {
                    bombs.push(bullet);
                    format!("thrown {prefab}")
                }
                WorldEvent::AbilityEntityGone { entity, position } if bombs.contains(&entity) => {
                    let off = (position[0] - her[0]).hypot(position[2] - her[2]);
                    format!("landed {}", off <= 1.5)
                }
                WorldEvent::PlayerHurt { victim, .. } if victim == alice => "Alice hurt".to_owned(),
                _ => continue,
            };
            told.push((ms, what));
        }
        let bob_hurt =
            |e: &WorldEvent| matches!(e, WorldEvent::PlayerHurt { victim, .. } if *victim == bob);
        told.extend(
            to(&events, 2)
                .iter()
                .filter(|e| bob_hurt(e))
                .map(|_| (ms, "Bob hurt".to_owned())),
        );
    }
    let at = |what: &str| {
        told.iter()
            .find(|(_, told)| told == what)
            .map(|(ms, _)| *ms)
    };
    let used = at("use").unwrap_or_else(|| panic!("{told:?}"));
    let thrown = at("thrown abilities/test/n9_bomb_projectile");
    let thrown = thrown.unwrap_or_else(|| panic!("{told:?}"));
    assert!((400..440).contains(&(thrown - used)), "{told:?}");
    assert_eq!(at("slow 0.5"), Some(used), "{told:?}");
    assert_eq!(at("unslowed"), Some(thrown), "{told:?}");
    let landed = at("landed true").unwrap_or_else(|| panic!("{told:?}"));
    assert!(
        !told.iter().any(|(_, what)| what == "landed false"),
        "{told:?}"
    );
    assert!(at("Alice hurt") >= Some(landed), "{told:?}");
    assert!(at("Bob hurt").is_none(), "{told:?}");
}

/// A timed use whose end state its set lacks runs on the engine (`FUN_14063b1b0`). Its end
/// starts its cooldown and ends it whether the state was found or not. The kind doesn't fall
/// back, as it does while that state is unread. The use ends when its begin's length is up. The
/// slow its begin's `movespeed_25` key put on the fae is lifted there.
#[test]
fn timed_use_without_end_state() {
    use libretrv_content::tables::{Clip, CreatureKeys, KeyTimes, Prefab, TIMED_USE, TimedUse};
    use libretrv_world::mobs::MobRole;
    let spin = Prefab {
        path: "abilities/test/keyless_spin".into(),
        components: vec![TIMED_USE],
        timed: Some(Box::new(TimedUse {
            length: 1.0,
            least: 0.35,
            begin: "spin_begin".into(),
            end: "spin_end".into(),
            cooldown: 5.0,
            mods: Vec::new(),
            held: None,
            unread: false,
        })),
        ..Prefab::default()
    };
    let clip = Clip {
        duration: 2.0,
        keys: vec![(0.1, "movespeed_25".to_owned())],
        ..Clip::default()
    };
    let begin = (LANDED_FAE.to_owned(), "spin_begin".to_owned());
    let keys: CreatureKeys = [(begin, KeyTimes { clips: vec![clip] })]
        .into_iter()
        .collect();
    let unread = landed_content(spin.clone(), Vec::new(), keys.clone());
    let content = landed_content(spin, Vec::new(), keys.with_absent(LANDED_FAE, "spin_end"));
    let kind = content.data.by_prefab(LANDED_FAE).unwrap();
    assert!(unread.mob_kinds[&kind].falls_back());
    assert!(!content.mob_kinds[&kind].falls_back());
    // Alice beside the fae: its use, its begin's slow, and the slow lifted at the begin's end.
    let mut t = stage(&content);
    let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    players(&mut t, Some(world), ["Alice"], Some(1e9));
    let start = Instant::now();
    let born = spawn_one(&mut t, content.mob_seed(kind, 1, MobRole::Normal), start);
    let [x, y, z] = born.position;
    put(&mut t, 1, [x + 1.5, y, z], [0.0; 3]);
    let (mut now, mut told, mut slows) = (start, Vec::new(), Vec::new());
    while now - start < Duration::from_secs(4) {
        now += TICK;
        let ms = (now - start).as_millis();
        for event in to(&t.registry.tick(now), 1) {
            match event {
                WorldEvent::MobAttack { mob, .. } if mob == born.entity => told.push((ms, "use")),
                WorldEvent::MobSheetChanged { mob, change } if mob == born.entity => {
                    let added = change.added.iter();
                    let added = added.filter(|(_, entry)| entry.modifier.label == "movespeed");
                    for (key, entry) in added {
                        assert_eq!(entry.modifier.amount, 0.25, "{change:?}");
                        slows.push(*key);
                        told.push((ms, "slowed"));
                    }
                    let lifted = change.removed.iter().filter(|key| slows.contains(key));
                    told.extend(lifted.map(|_| (ms, "lifted")));
                }
                _ => {}
            }
        }
    }
    let at = |what| {
        told.iter()
            .find(|(_, told)| *told == what)
            .map(|(ms, _)| *ms)
    };
    let used = at("use").unwrap_or_else(|| panic!("{told:?}"));
    let slowed = at("slowed").unwrap_or_else(|| panic!("{told:?}"));
    let lifted = at("lifted").unwrap_or_else(|| panic!("{told:?}"));
    assert!((80..=160).contains(&(slowed - used)), "{told:?}");
    assert!((1_000..=1_080).contains(&(lifted - used)), "{told:?}");
}

/// A boss of the Teleport mod struck by Alice comes to her side and never moves her. One of its
/// reverse, Teleport Summon, a mod of its own (wiki), takes her from where she stood to its side
/// (0x14A, `FUN_1407a2f30`; their captured 0x12C chances and cooldowns). The boss's move is sent
/// still, hers a `PlayerTaken`.
#[test]
fn teleport_mod_boss_reaches_striker() {
    use libretrv_world::mobs::MobRole;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    let knight = content.data.by_prefab("npc/shadow_knight").unwrap();
    assert!(!content.mob_kinds[&knight].falls_back());
    let [alice] = players(&mut t, None, ["Alice"], Some(1e12));
    put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
    let wight = content.data.by_prefab("npc/biped_wight_king_boss").unwrap();
    let modded = |affix: &str| {
        let mut seed = content.mob_seed(wight, 13, MobRole::Boss);
        seed.tags.insert(0, "affixes".to_owned());
        seed.affix = Some(affix.to_owned());
        seed
    };
    let flat = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
    // Alice's blow, heard but far from deadly: a swing at whatever comes near her, a shot along
    // +x from `from`.
    let reach = libretrv_world::combat::MeleeReach {
        shape: libretrv_content::tables::MeleeShape::Sphere { radius: 12.0 },
        on_bone: false,
        sweep: None,
    };
    let swing = Strike::Melee {
        yaw: None,
        reach,
        ability: false,
    };
    let shot = |[x, y, z]: [f32; 3]| Strike::Shot {
        origin: [x + 1.0, y + 1.0, z],
        direction: [1.0, 0.0, 0.0],
    };
    let blow = libretrv_content::tables::DamageInfo {
        flat: 1_000,
        damage_type: 0,
        ..libretrv_content::tables::DamageInfo::DEFAULT
    };
    // `ticks` ticks from `from`, Alice striking at each: the first still move of `boss` within 3
    // of `near`, and where Alice was first taken.
    let watch =
        |t: &mut Harness, (boss, strike): (EntityId, Strike), near, from: Instant, ticks| {
            let (mut came, mut taken) = (None, None);
            for step in 1..=ticks {
                let at = from + TICK * step;
                let _ =
                    (t.registry).strike(SessionId(1), strike.clone(), Some(&blow), at, &|_| true);
                for event in to(&t.registry.tick(at), 1) {
                    match event {
                        WorldEvent::MobMoved {
                            mob,
                            position,
                            velocity,
                            ..
                        } if mob == boss && velocity == [0.0; 3] && flat(position, near) < 3.0 => {
                            came.get_or_insert(position);
                        }
                        WorldEvent::PlayerTaken { entity, spawn } if entity == alice => {
                            taken.get_or_insert(spawn.to_array());
                        }
                        _ => {}
                    }
                }
            }
            (came, taken)
        };
    let now = Instant::now();
    let comes = spawn_one(&mut t, modded("teleport"), now);
    let [x, y, z] = comes.position;
    let away = [x + 9.0, y, z];
    put(&mut t, 1, away, [0.0; 3]);
    let (came, taken) = watch(&mut t, (comes.entity, swing), away, now, 120);
    assert!(
        came.is_some() && taken.is_none(),
        "came {came:?}, taken {taken:?}"
    );
    // The summoner, standing (its chance may come late), Alice 9 blocks from it: she is taken to
    // its side, far from where she stood.
    let now = now + TICK * 120;
    let mut summoner = modded("teleport_summon");
    summoner.walks = false;
    let summons = spawn_one(&mut t, summoner, now);
    let [x, y, z] = summons.position;
    let stood = [x - 9.0, y, z];
    put(&mut t, 1, stood, [0.0; 3]);
    let (_, taken) = watch(&mut t, (summons.entity, shot(stood)), stood, now, 120);
    let taken = taken.unwrap_or_else(|| panic!("never taken from {stood:?}"));
    assert!(
        flat(taken, summons.position) < 3.0,
        "{taken:?} {:?}",
        summons.position
    );
    assert!(flat(taken, stood) > 5.0, "{taken:?} {stood:?}");
}

/// An Uber boss rolled with a named mod (mob_tiers.yaml's `mods`) wears its ability in the slot
/// past its own and uses it on Alice, told and on the engine. A large caterpillar's death splits
/// it in two small ones, born at its level with its tier's numbers (needs `TRV_INSTALL`).
#[test]
fn uber_boss_wears_mod_ability() {
    use libretrv_world::mobs::MobRole;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], Some(1e12));
    put(&mut t, 1, [1.5, 32.0, -0.5], [0.0; 3]);
    let now = Instant::now();
    let data = &content.data;
    // A level 13 (Uber 10) lair boss, affixed, rolled with Nova.
    let wight = data.by_prefab("npc/biped_wight_king_boss").unwrap();
    let mut seed = content.mob_seed(wight, 13, MobRole::Boss);
    seed.tags.insert(0, "affixes".to_owned());
    seed.affix = Some("nova".to_owned());
    let own = seed.prefab.as_ref().unwrap().brain_abilities().len();
    let boss = spawn_one(&mut t, seed, now);
    let nova = "abilities/npc/affixes/nova";
    let slot = u8::try_from(own).unwrap();
    assert_eq!(boss.added, [(slot, nova.to_owned())]);
    assert!(boss.slots.iter().any(|&(held, _)| held == slot));
    assert_eq!(boss.tags[0], "affixes");
    // Alice beside it: it uses Nova on her, its eight bullets fanned from it.
    let mut used = None;
    let mut bullets = 0;
    for step in 1..=60 {
        let at = now + TICK * step;
        for event in to(&t.registry.tick(at), 1) {
            match event {
                WorldEvent::MobAttack { mob, slot: was, .. }
                    if mob == boss.entity && was == slot =>
                {
                    used.get_or_insert(step);
                }
                WorldEvent::BulletFired { owner, prefab, .. }
                    if owner == boss.entity && prefab.ends_with("nova_bullet") =>
                {
                    bullets += 1;
                }
                _ => {}
            }
        }
    }
    assert!(used.is_some(), "Nova never used");
    assert!(bullets >= 8, "{bullets} bullets");

    // A level 7 large caterpillar struck dead: two small ones, at its level and their tier's.
    let large = data.by_prefab("npc/caterpillar_large").unwrap();
    let small = data.by_prefab("npc/caterpillar_small").unwrap();
    let parent = spawn_one(&mut t, content.mob_seed(large, 7, MobRole::Normal), now);
    let [x, y, z] = parent.position;
    put(&mut t, 1, [x - 1.5, y, z], [0.0; 3]);
    let shape = libretrv_content::tables::MeleeShape::Sphere { radius: 4.0 };
    let reach = libretrv_world::combat::MeleeReach {
        shape,
        on_bone: false,
        sweep: None,
    };
    let swing = Strike::Melee {
        yaw: Some(std::f32::consts::FRAC_PI_2),
        reach,
        ability: false,
    };
    let blow = libretrv_content::tables::DamageInfo {
        flat: 1_000_000_000,
        damage_type: 0,
        ..libretrv_content::tables::DamageInfo::DEFAULT
    };
    let later = now + TICK * 61;
    let struck = t
        .registry
        .strike(SessionId(1), swing, Some(&blow), later, &|_| true);
    let mut told = to(&struck.unwrap().events, 1);
    told.extend(to(&t.registry.tick(later + TICK), 1));
    let children: Vec<MobView> = (told.into_iter())
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) if view.kind == data.mob(small).name => Some(*view),
            _ => None,
        })
        .collect();
    assert_eq!(children.len(), 2, "{children:?}");
    let own = content.mob_seed(small, 7, MobRole::Normal);
    for child in &children {
        assert_eq!(child.level, parent.level);
        assert_eq!(child.level, Some(7));
        assert_eq!(child.max_health, own.max_health);
        assert!(child.added.is_empty() && !child.tags.iter().any(|tag| tag == "affixes"));
    }
}

/// The sea dragon at L12, born as its dragon lair's boss is (a large dungeon's boss, affixed),
/// from the game's prefab. It has 377,000,000 health, 75,400,000 on its sheet times its
/// passive's * 5 in its spawn. Its stat 12 is 7,200, and its scale 4.8375, its prefab's 2.15 *
/// 1.5 * 1.5 (needs `TRV_INSTALL`).
#[test]
fn sea_dragon_l12_spawn_stats() {
    use libretrv_world::mobs::MobRole;
    let Some((content, mut t)) = titan_stage() else {
        return;
    };
    players(&mut t, None, ["Alice"], Some(1e12));
    put(&mut t, 1, [4.5, 32.0, -0.5], [0.0; 3]);
    let data = &content.data;
    let dragon = data.by_prefab("npc/dragonboss_eggkeeper_water").unwrap();
    let seed = content.mob_seed(dragon, 12, MobRole::DungeonBoss);
    let seed = data.spawn_layers().boss_affixed(seed, 12);
    let prefab = seed.prefab.clone().unwrap();
    let spawned = t.registry.spawn_mobs(SessionId(1), seed, 1, Instant::now());
    let view = (to(&spawned.unwrap().events, 1).into_iter())
        .find_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(view),
            _ => None,
        })
        .unwrap();
    assert_eq!(view.tags, ["affixes"]);
    assert_eq!(
        (view.max_health, view.health),
        (75_400_000.0, 377_000_000.0)
    );
    let stat = |index| {
        view.told
            .iter()
            .find(|(stat, _)| *stat == index)
            .map(|t| t.1)
    };
    assert!(
        (stat(12).unwrap() - 7_200.0).abs() < 0.01,
        "{:?}",
        view.told
    );
    // Its 0x2E f4: its prefab's scale times its own.
    let own = prefab.scale.unwrap();
    assert!((own - 2.15).abs() < 1e-6, "{own}");
    assert!((own * view.scale - 4.8375).abs() < 1e-5, "{}", view.scale);
    assert_eq!(view.level, Some(12));
}
