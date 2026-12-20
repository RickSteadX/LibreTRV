//! Dungeon chests: their hits, pieces, styles, recipes and drop tables.

use super::*;

/// Alice (session 1) in a world of zone level `zone` and `content`, [`content_for_shots`]'s, her
/// bullets at their shooter's speed, after her blows felled its dungeon's boss. Returns the
/// world, her entity, the chest the boss left and where, and when it came.
fn chest_world(
    content: Arc<libretrv_world::WorldContent>,
    zone: u8,
) -> (Harness, WorldId, EntityId, (EntityId, [f32; 3]), Instant) {
    chest_world_of(content, zone, kits)
}

/// [`chest_world`], its dungeons of `kits`.
fn chest_world_of(
    content: Arc<libretrv_world::WorldContent>,
    zone: u8,
    kits: fn() -> Kits,
) -> (Harness, WorldId, EntityId, (EntityId, [f32; 3]), Instant) {
    let mut t = harness_of(Store::open_in_memory().unwrap(), content, kits);
    let zone = ZoneLevel::new(zone).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let mut seed = PlayerSeed::new(t.account("Alice"));
    // Its bullets at their shooter's speed.
    seed.base_stats[27] = 1.0;
    let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
    let shooter = joined_entity(&joined.unwrap(), 1);
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    step(&mut t, [here[0] + 1.5, here[1], here[2]]);
    // The dungeon wakes, its boss falls to her blows, and its chest comes.
    let start = Instant::now();
    t.registry.tick(start);
    let (mut now, mut chest) = (start, None);
    while chest.is_none() {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(5), "no chest");
        let struck = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&BLOW), now, &everyone)
            .unwrap();
        let mut told = to(&struck.events, 1);
        told.extend(to(&t.registry.tick(now), 1));
        chest = told.into_iter().find_map(|event| match event {
            WorldEvent::PropSpawned {
                entity,
                prop: Prop::Chest(..),
                position,
                ..
            } => Some((entity, position)),
            _ => None,
        });
    }
    (t, world, shooter, chest.unwrap(), now)
}

/// A chest breaks at its hits by strike and bullet on its prefab's box
/// (`chest_quest_standard_small`, `chest_quest_shadow`).
#[test]
fn chest_breaks_on_third_hit() {
    use libretrv_world::{
        HitKind, abilities::AbilityInput, ability_entities::ShotHit, combat::SHOT_RADIUS,
    };
    let (mut t, _, shooter, (chest, at), now) = chest_world(content_for_shots(1.0, 3.0), 1);
    let hits = |chest: EntityId, events: &[WorldEvent]| -> Vec<(HitKind, u8)> {
        let hit = |event: &WorldEvent| match event {
            WorldEvent::PropHit {
                entity,
                kind,
                health_after,
                ..
            } if *entity == chest => Some((*kind, *health_after)),
            _ => None,
        };
        events.iter().filter_map(hit).collect()
    };
    let shot_from = |x: f32| Strike::Shot {
        origin: [x, at[1] + 1.0, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    let strike = |t: &mut Harness, kind: Strike, damage: Option<&DamageInfo>, ms: u64| {
        let now = now + Duration::from_millis(ms);
        let outcome = t
            .registry
            .strike(SessionId(1), kind, damage, now, &everyone);
        to(&outcome.unwrap().events, 1)
    };
    fn place(events: &[WorldEvent], wanted: impl Fn(&WorldEvent) -> bool) -> usize {
        let found = events.iter().position(wanted);
        found.unwrap_or_else(|| panic!("{events:?}"))
    }
    // 1. A mob on the line before the chest: the shot meets it and reaches no chest.
    step(&mut t, [at[0] - 4.5, at[1], at[2]]);
    let foe = mob("fae", 10_000.0);
    let spawned = t.registry.spawn_mobs(SessionId(1), foe, 1, now).unwrap();
    let foe = spawned.mobs[0].clone();
    assert!(foe.position[0] < at[0] && (foe.position[2] - at[2]).abs() < SHOT_RADIUS);
    let first = strike(&mut t, shot_from(at[0] - 4.5), None, 100);
    assert!(first.iter().any(|event| matches!(
        event, WorldEvent::MobHit { mob, .. } if *mob == foe.entity
    )));
    // 2. A swing reaches the mob and the chest: the mob, the chest, then the settled kill's
    // experience.
    step(&mut t, [at[0] - 2.5, at[1], at[2]]);
    let yaw = Some(std::f32::consts::FRAC_PI_2);
    let second = strike(&mut t, Strike::Swing { yaw }, Some(&BLOW), 200);
    let died = place(&second, |event| {
        matches!(event, WorldEvent::MobHit { died: true, .. })
    });
    let gained = place(&second, |event| {
        matches!(event, WorldEvent::ExperienceGained { .. })
    });
    let struck = place(&second, |event| matches!(event, WorldEvent::PropHit { .. }));
    assert!(died < struck && struck < gained, "{second:?}");
    // 3. The mob dead, a shot along the same line reaches the chest.
    let third = strike(&mut t, shot_from(at[0] - 2.5), None, 300);
    // 4. The engine's bullet from the same spot: its first sweep stops just short of the chest,
    // so the first tick breaks it and that tick's drain drops its loot.
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 2.5, at[1] + 1.0, at[2]],
        direction: [2.5, -0.5, 0.0],
    };
    let mut input = Vec::new();
    for (ms, given) in [(400, begin), (410, fired)] {
        let now = now + Duration::from_millis(ms);
        input.extend(to(&t.registry.ability_input(SessionId(1), given, now), 1));
    }
    let mut ticks = Vec::new();
    for ms in (440..=800).step_by(40) {
        ticks.extend(to(&t.registry.tick(now + Duration::from_millis(ms)), 1));
    }
    let made = [&first, &second, &third, &input, &ticks].map(|events| hits(chest, events));
    let (swing, shot) = (HitKind::Swing, HitKind::Shot);
    let wanted = [
        vec![],
        vec![(swing, 2)],
        vec![(shot, 1)],
        vec![],
        vec![(shot, 0)],
    ];
    assert_eq!(made, wanted, "{input:?} {ticks:?}");
    let mob_hit = |event: &WorldEvent| matches!(event, WorldEvent::MobHit { .. });
    assert!(!input.iter().chain(&ticks).any(mob_hit));
    let broke = place(
        &ticks,
        |event| matches!(event, WorldEvent::PropHit { attacker, .. } if *attacker == shooter),
    );
    let dropped = place(
        &ticks,
        |event| matches!(event, WorldEvent::LootSpawned(cube) if cube.owner == shooter),
    );
    let removed = place(
        &ticks,
        |event| matches!(event, WorldEvent::PropRemoved { entity, position } if *entity == chest && *position == at),
    );
    assert!(broke < dropped && dropped < removed, "{ticks:?}");
    // 5. The shadow chest's box: a bullet 0.1 over its lid passes, ten into its side, at its top
    // corner (1.4 up, 0.7 aside) and its foot (0.1 up) by turns, open it.
    let (mut t, _, _, (chest, at), now) = chest_world(content_for_shots(1.5, 10.0), 1);
    let later = |ms| now + Duration::from_millis(ms);
    step(&mut t, [at[0] - 2.5, at[1], at[2]]);
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
        hit: ShotHit::Full,
    };
    t.registry.ability_input(SessionId(1), begin, later(10));
    let mut shoot = |[height, aside]: [f32; 2], ms: u64| {
        let fired = AbilityInput::Shot {
            counter: 1,
            origin: [at[0] - 2.5, at[1] + height, at[2] + aside],
            direction: [1.0, 0.0, 0.0],
        };
        let mut told = to(&t.registry.ability_input(SessionId(1), fired, later(ms)), 1);
        for tick in 1..=4 {
            told.extend(to(&t.registry.tick(later(ms + tick * 40)), 1));
        }
        hits(chest, &told)
    };
    assert_eq!(shoot([1.6, 0.0], 100), []);
    let mut side = Vec::new();
    for (aim, n) in [[1.4, 0.7], [0.1, 0.0]].into_iter().cycle().zip(1..=10) {
        side.extend(shoot(aim, 100 + n * 200));
    }
    assert_eq!(
        side,
        (0..10).rev().map(|left| (shot, left)).collect::<Vec<_>>()
    );
    // Where `TRV_INSTALL` names one, its shadow chest's box and its totem's capsule are read.
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let body = |prop| {
        let path = libretrv_world::data::Data::builtin().prop_prefab(prop);
        let data = install
            .read(&format!("prefabs/{path}.binfab"))
            .expect("held");
        let prefab = libretrv_content::tables::Prefab::read(path, &data).expect("a prefab");
        let body = prefab.rigid_body.expect("a body");
        (body.aabb, body.capsule.map(|capsule| capsule.radius))
    };
    assert_eq!(body(Prop::ShadowChest), (Some([1.5; 3]), None));
    assert_eq!(body(Prop::Skulls), (None, Some(1.0)));
}

#[test]
fn pvp_hits_chest_last() {
    use libretrv_world::{abilities::AbilityInput, ability_entities::ShotHit};
    let (mut t, world, alice, (chest, at), now) = chest_world(content_for_shots(1.0, 3.0), 1);
    let later = |ms| now + Duration::from_millis(ms);
    // PvP on; Bob beside the chest, off the line from Alice to it, and a fae on that line
    // (tuning.yaml's first `admin_spawn` offset, [3, 0, 0], puts it 3 blocks toward the chest).
    t.registry
        .set_pvp(&mut t.store, server(), world, true, None)
        .unwrap();
    let bob = PlayerSeed::new(t.account("Bob"));
    t.registry
        .join(&mut t.store, world, SessionId(2), bob)
        .unwrap();
    let beside = Position::new(at[0] - 1.0, at[1], at[2] + 1.5);
    t.registry
        .move_player(SessionId(2), beside, Rotation::default(), [0.0; 3])
        .unwrap();
    step(&mut t, [at[0] - 4.5, at[1], at[2]]);
    let fae = mob("fae", 10_000.0);
    t.registry.spawn_mobs(SessionId(1), fae, 1, now).unwrap();
    // What Alice's hits land on, in order; the chest with its hits left.
    let landed = |events: Vec<WorldEvent>| {
        let mut on: Vec<String> = events
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::MobHit { attacker, .. } if attacker == alice => Some("mob".into()),
                WorldEvent::PlayerHurt { attacker, .. } if attacker == alice => {
                    Some("player".into())
                }
                WorldEvent::PropHit {
                    entity,
                    health_after,
                    ..
                } if entity == chest => Some(format!("chest {health_after}")),
                _ => None,
            })
            .collect();
        on.dedup();
        on
    };
    // 1. Her bullet meets the fae, its area takes Bob and the chest after it, and the engine's hit
    // takes 1 of the chest's 3.
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: AREA_SHOOTER.into(),
        hit: ShotHit::Full,
    };
    let fired = AbilityInput::Shot {
        counter: 1,
        origin: [at[0] - 4.5, at[1] + 1.0, at[2]],
        direction: [1.0, 0.0, 0.0],
    };
    let mut shot = Vec::new();
    for (ms, input) in [(0, begin), (10, fired)] {
        let told = t.registry.ability_input(SessionId(1), input, later(ms));
        shot.extend(to(&told, 1));
    }
    for ms in (40..=200).step_by(40) {
        shot.extend(to(&t.registry.tick(later(ms)), 1));
    }
    assert_eq!(landed(shot), ["mob", "player", "chest 2"]);
    // 2. Her ability, past Bob's hit window, reaches the three: the fae, then Bob, then the chest.
    let poke = DamageInfo {
        flat: 100,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let struck = t
        .registry
        .strike(
            SessionId(1),
            Strike::Ability,
            Some(&poke),
            later(600),
            &everyone,
        )
        .unwrap();
    assert_eq!(landed(to(&struck.events, 1)), ["mob", "player", "chest 1"]);
}

/// A lair chest broken at zone level 8 gives each player near it in its dungeon its own two
/// pieces, which its own class wears. Each also gets its own roll of the chest's tags with its
/// find. One past the chest's reach gets nothing.
#[test]
fn chest_rolls_per_nearby_player() {
    use libretrv_content::tables::{ClassGear, Equip, Gear, ItemCatalog, ItemDef, Prefab, Prefabs};
    use libretrv_content::tables::{item_type, prefab_key, slot_type};
    use libretrv_world::loot_tags::{Found, LootTags};
    use libretrv_world::{ItemData, data::DropRarity};
    const BOX: &str = "item/lootbox/zq_box";
    let chest = Prefab {
        path: prefab_key(libretrv_world::data::Data::builtin().prop_prefab(LAIR_CHEST)),
        stats: Some(vec![0.0, 0.0, 3.0]),
        tags: vec!["zq_drop".into()],
        loot: Some(LAIR_LOOT),
        ..Default::default()
    };
    let tags = LootTags::parse(
        "zq_drop: [{chance: 100, items: {item/lootbox/zq_box: [1, 1]},
                    found: {particles: zq.pkfx, sound: zq_sound, text: $ZqFound}}]",
    );
    let piece = |path: &str, kind, slot| ItemDef {
        category: "Equipment".into(),
        name_key: format!("$prefabs_loot_{}_name", path.replace('/', "_")),
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new(path)
    };
    let (hat, sword, staff) = (
        "equipment/zq_hat",
        "equipment/zq_sword",
        "equipment/zq_staff",
    );
    let zq_box = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(BOX)
    };
    let items = vec![
        piece(hat, item_type::HAT, slot_type::HAT),
        piece(sword, item_type::WEAPON_MELEE, slot_type::WEAPON),
        piece(staff, item_type::WEAPON_STAFF, slot_type::WEAPON),
        zq_box,
    ];
    let wears = |kind| ClassGear {
        item_types: vec![kind],
        ..ClassGear::default()
    };
    let class_gear = [
        ("knight".into(), wears(item_type::WEAPON_MELEE)),
        ("icemage".into(), wears(item_type::WEAPON_STAFF)),
    ];
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let content = content.with_items(ItemCatalog::from_items(items));
    let content = content.with_class_gear(class_gear.into_iter().collect());
    let content = Arc::new(content.with_loot_tags(tags.unwrap()));
    let class = |key| content.classes.by_key(key).unwrap().id;
    let (mut t, world, alice, (_, at), now) = chest_world(Arc::clone(&content), 8);
    // Alice a knight beside the chest; Bob an ice mage 10 blocks over it and Carol 60, both in
    // its dungeon's columns.
    t.registry
        .switch_class(&mut t.store, SessionId(1), class("knight"))
        .unwrap();
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let mut entities = vec![alice];
    for (session, name, up) in [(2, "Bob", 10.0), (3, "Carol", 60.0)] {
        let seed = PlayerSeed::new(t.account(name));
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        entities.push(joined_entity(&joined.unwrap(), session));
        let over = Position::new(at[0], at[1] + up, at[2]);
        t.registry
            .move_player(SessionId(session), over, Rotation::default(), [0.0; 3])
            .unwrap();
    }
    t.registry
        .switch_class(&mut t.store, SessionId(2), class("icemage"))
        .unwrap();
    let mut told = Vec::new();
    for hit in 1..=3 {
        let at = now + Duration::from_millis(500 * hit);
        let swing = Strike::Swing { yaw: None };
        let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
        told.extend(struck.unwrap().events);
    }
    // Each one's waiting pieces and collected boxes, as Alice is told of every cube, and the
    // finds each is told.
    let pieces = |owner| -> Vec<(String, i64)> {
        let cubes = told.iter().filter_map(|outgoing| match &outgoing.event {
            WorldEvent::LootSpawned(cube) if outgoing.to == SessionId(1) && cube.owner == owner => {
                let ItemData::Gear(gear) = &cube.data else {
                    panic!("no rolled piece: {cube:?}");
                };
                assert!(!cube.collects_itself, "it waits for Loot");
                Some((cube.prefab.clone(), gear.rarity))
            }
            _ => None,
        });
        cubes.collect()
    };
    let boxes = |owner| {
        let collected = told.iter().filter(|outgoing| {
            matches!(&outgoing.event, WorldEvent::LootCollected(cube)
                if outgoing.to == SessionId(1) && cube.owner == owner && cube.prefab == BOX)
        });
        collected.count()
    };
    let finds = |session| {
        let found = told.iter().filter(|outgoing| {
            outgoing.to == SessionId(session) && matches!(outgoing.event, WorldEvent::ItemFound(_))
        });
        found
            .map(|outgoing| outgoing.event.clone())
            .collect::<Vec<_>>()
    };
    let gear = &libretrv_world::data::Data::builtin().loot().gear;
    let row = gear.rarity.iter().find(|row| row.zones[1] >= 8).unwrap();
    let drawn = |rarity: i64| {
        let of = |weights: &std::collections::BTreeMap<DropRarity, u32>| {
            weights.contains_key(&DropRarity::Is(rarity))
        };
        of(&row.weights.weights)
            || row.weights.weights.contains_key(&DropRarity::Shadow) && of(&gear.shadow.weights)
    };
    let found = WorldEvent::ItemFound(Found {
        particles: "zq.pkfx".into(),
        sound: "zq_sound".into(),
        text: "$ZqFound".into(),
    });
    for (session, own) in [(1, sword), (2, staff)] {
        let mine = pieces(entities[session - 1]);
        assert_eq!(mine.len(), 2, "{mine:?}");
        assert!(
            mine.iter()
                .all(|(item, _)| [hat, own].contains(&item.as_str())),
            "{mine:?}"
        );
        assert!(mine.iter().all(|&(_, rarity)| drawn(rarity)), "{mine:?}");
        assert_eq!(boxes(entities[session - 1]), 1);
        assert_eq!(finds(session as u64), std::slice::from_ref(&found));
    }
    assert_eq!((pieces(entities[2]).len(), boxes(entities[2])), (0, 0));
    assert!(finds(3).is_empty());
}

/// A lair chest's pieces at zone level 8 each wear a style of the Legendary group, the rarity
/// they were drawn at. Or they wear one of the group of the chest's biome, about as often
/// (data/loot.yaml's `gear.looks`). They never wear one of a costume's, a style vault's or a
/// style in progress, though the hat pool holds them.
#[test]
fn chest_pieces_wear_one_style() {
    use libretrv_content::tables::{Appearance, Equip, Gear, ItemCatalog, ItemDef, LootSpec};
    use libretrv_content::tables::{Prefab, Prefabs, appearance_type, item_type};
    use libretrv_content::tables::{prefab_key, slot_type};
    let data = libretrv_world::data::Data::builtin();
    let chest = Prefab {
        path: prefab_key(data.prop_prefab(LAIR_CHEST)),
        stats: Some(vec![0.0, 0.0, 3.0]),
        loot: Some(LootSpec {
            count: 40.0,
            ..LAIR_LOOT
        }),
        ..Default::default()
    };
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    // One hat style in each rarity's and biome's group, and in three groups no piece may wear.
    let looks = &data.loot().gear.looks;
    let barred = ["Costume Hat Styles", "Hat Style Vault", "InProgress"].map(String::from);
    let groups = (looks.rarities.values().chain(looks.biomes.values()))
        .cloned()
        .chain(barred);
    let style = |group: &str| Appearance {
        blueprint: format!("{group}.blueprint"),
        name_key: format!("$zq_{group}_name"),
        description_key: String::new(),
        appearance_type: appearance_type::HAT,
        tags: Vec::new(),
        prefab: String::new(),
    };
    let groups = groups
        .map(|group| (group.clone(), vec![style(&group)]))
        .collect();
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let mut content = content.with_items(ItemCatalog::from_items(vec![hat]));
    content.style_groups = [(item_type::HAT, groups)].into();
    let (mut t, world, alice, (_, at), now) = chest_world(Arc::new(content), 8);
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let mut told = Vec::new();
    for hit in 1..=3 {
        let at = now + Duration::from_millis(500 * hit);
        let swing = Strike::Swing { yaw: None };
        let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
        told.extend(to(&struck.unwrap().events, 1));
    }
    // Each piece's group, by its style's model.
    let mut worn = std::collections::BTreeMap::new();
    for event in &told {
        if let WorldEvent::LootSpawned(cube) = event
            && cube.owner == alice
            && let libretrv_world::ItemData::Gear(gear) = &cube.data
        {
            let look = gear.look.as_ref().expect("a piece with no style");
            let group = look.blueprint.trim_end_matches(".blueprint").to_owned();
            *worn.entry(group).or_insert(0) += 1;
        }
    }
    // The chest's biome: its dungeon's zone's.
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (hex, _) = ground.mapped_dungeons().remove(0);
    let biome = ground.recipe().zones[ground.layout().zone_of(hex).unwrap()].biome;
    let biome = looks
        .biomes
        .get(&biome)
        .expect("a chest in a biome with no styles");
    let seen: std::collections::BTreeSet<&str> = worn.keys().map(String::as_str).collect();
    assert_eq!(seen, [biome.as_str(), "Legendary"].into(), "{worn:?}");
    assert_eq!(worn.values().sum::<i32>(), 40, "{worn:?}");
    assert!((10..=30).contains(&worn[biome]), "{worn:?}");
}

/// A large dungeon's boss at zone level 8 leaves the large chest. It gives each player near it
/// three pieces and data/loot_tags.yaml's `dungeonchest` and `largechest` rows. It also gives
/// Gearcrafter's Vaults, the zone's gem boxes and `largechest`'s Glim. A lair's chest at zone 1
/// gives neither a vault, a gem box nor a Chaos Chest. It gives but three Glim and 2 to 4 Delve Key
/// Fragments 9 times in 10 (the new-account capture's 10 chests at zones 0 to 2).
#[test]
fn large_chest_gives_three_pieces() {
    use libretrv_content::tables::{Equip, Gear, ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs};
    use libretrv_content::tables::{item_type, prefab_key, slot_type};
    use libretrv_world::loot_tags::LootTags;
    const VAULT: &str = "item/lootbox/gearcrafting";
    const GLIM: &str = "item/crafting/warpseed";
    const FRAGMENT: &str = "item/crafting/delvekey_01_fragment";
    const CHAOS: &str = "item/lootbox/chaoschest_notrade";
    let data = libretrv_world::data::Data::builtin();
    let gem_box = format!("item/lootbox/gems/{}", data.loot().gem_boxes[&8]);
    // The install's two chests: their 0xD4 tags and 0x4E f7.
    let chest = |class, own: [&str; 2], count| Prefab {
        path: prefab_key(data.prop_prefab(Prop::Chest(Biome::Sea, class))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        tags: (own.into_iter())
            .chain(["raredrop", "chaoschestdrop", "fluxrockcommon"])
            .chain(["fluxrockuncommon", "fluxrockrare", "foci_gem_box_timer"])
            .map(String::from)
            .collect(),
        loot: Some(LootSpec { count, ..LAIR_LOOT }),
        ..Default::default()
    };
    let chests = [
        chest(KitClass::Lair, ["smallchest", "lairchest"], 2.0),
        chest(KitClass::Large, ["largechest", "dungeonchest"], 3.0),
    ];
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![hat, stack(VAULT), stack(&gem_box), stack(GLIM)];
    let items = [items, vec![stack(FRAGMENT), stack(CHAOS)]].concat();
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs(chests));
    let content = Arc::new(content.with_items(ItemCatalog::from_items(items)));
    // What each player of `entities` got of the chest Alice breaks: its pieces, then each
    // stack's count by prefab.
    let open = |zone, kits| {
        let (mut t, world, alice, (_, at), now) = chest_world_of(Arc::clone(&content), zone, kits);
        step(&mut t, [at[0] + 0.5, at[1], at[2]]);
        let seed = PlayerSeed::new(t.account("Bob"));
        let joined = t.registry.join(&mut t.store, world, SessionId(2), seed);
        let bob = joined_entity(&joined.unwrap(), 2);
        let over = Position::new(at[0], at[1] + 10.0, at[2]);
        t.registry
            .move_player(SessionId(2), over, Rotation::default(), [0.0; 3])
            .unwrap();
        let mut told = Vec::new();
        for hit in 1..=3 {
            let at = now + Duration::from_millis(500 * hit);
            let swing = Strike::Swing { yaw: None };
            let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
            told.extend(to(&struck.unwrap().events, 1));
        }
        [alice, bob].map(|owner| {
            let (mut pieces, mut stacks) = (0, std::collections::BTreeMap::new());
            for event in &told {
                match event {
                    WorldEvent::LootSpawned(cube) if cube.owner == owner => {
                        assert!(matches!(cube.data, libretrv_world::ItemData::Gear(_)));
                        pieces += 1;
                    }
                    WorldEvent::LootCollected(cube) if cube.owner == owner => {
                        *stacks.entry(cube.prefab.clone()).or_insert(0) += cube.count;
                    }
                    _ => {}
                }
            }
            (pieces, stacks)
        })
    };
    // `dungeonchest`'s counts, and at most one more of each from `raredrop`'s rows at zone 8.
    let tables = LootTags::builtin();
    let rows = tables.rolls("dungeonchest");
    let [vaults, most] = *rows.iter().find_map(|row| row.items.get(VAULT)).unwrap();
    let [boxes, most_boxes] = rows.iter().find_map(|row| row.gem_box).unwrap();
    // And `largechest`'s Glim, fragments and gem boxes, the egg chest's.
    let large = tables.rolls("largechest");
    let [large_boxes, most_large] = large.iter().find_map(|row| row.gem_box).unwrap();
    let (boxes, most_boxes) = (boxes + large_boxes, most_boxes + most_large);
    let large_glim = large.iter().find_map(|row| row.items.get(GLIM)).unwrap()[0];
    let rare = tables.rolls("raredrop").iter();
    let rare = rare.filter(|row| {
        row.zones
            .is_none_or(|[low, high]| (low..=high).contains(&8))
    });
    let rare_vaults: u32 = rare
        .clone()
        .filter_map(|row| row.items.get(VAULT))
        .map(|counts| counts[1])
        .sum();
    let rare_boxes: u32 = rare
        .filter_map(|row| row.gem_box)
        .map(|counts| counts[1])
        .sum();
    let within =
        |low, high, count: Option<&u32>| (low..=high).contains(&count.copied().unwrap_or(0));
    for (pieces, stacks) in open(8, large_kits) {
        assert_eq!(pieces, 3);
        assert!(
            within(vaults, most + rare_vaults, stacks.get(VAULT)),
            "{stacks:?}"
        );
        let most_boxes = most_boxes + rare_boxes;
        assert!(
            within(boxes, most_boxes, stacks.get(&gem_box)),
            "{stacks:?}"
        );
        assert_eq!(stacks.get(GLIM), Some(&large_glim), "{stacks:?}");
    }
    for (pieces, stacks) in open(1, kits) {
        assert_eq!(pieces, 2);
        let gem_boxes = stacks
            .keys()
            .filter(|path| path.starts_with("item/lootbox/gems/"));
        assert!(
            !stacks.contains_key(VAULT) && gem_boxes.count() == 0,
            "{stacks:?}"
        );
        assert!(!stacks.contains_key(CHAOS), "{stacks:?}");
        assert_eq!(stacks.get(GLIM), Some(&3), "{stacks:?}");
        let fragments = stacks.get(FRAGMENT).copied().unwrap_or(0);
        assert!(fragments == 0 || (2..=4).contains(&fragments), "{stacks:?}");
    }
}

/// The biomes whose recipe lairs [`recipe_kits`] holds, each with its land word and its Recipe
/// (the install's `item/unlocker/recipe_<word>`).
const RECIPES: [(Biome, &str, &str); 8] = [
    (
        Biome::Highlands,
        "highlands",
        "item/unlocker/recipe_highlands",
    ),
    (Biome::Undead, "undead", "item/unlocker/recipe_undead"),
    (Biome::Fae, "fae", "item/unlocker/recipe_fae"),
    (Biome::Frontier, "frontier", "item/unlocker/recipe_frontier"),
    (Biome::Tundra, "tundra", "item/unlocker/recipe_tundra"),
    (Biome::Candy, "candy", "item/unlocker/recipe_candy"),
    (Biome::Dragon, "dragon", "item/unlocker/recipe_dragon"),
    (Biome::Dino, "dino", "item/unlocker/recipe_dino"),
];

/// [`kits`]' room as the dungeon archive's recipe lair (`shrine/<land>/recipe*`) of each of
/// [`RECIPES`]' lands.
fn recipe_kits() -> Kits {
    let rooms = kits();
    let lairs = RECIPES.map(|(_, land, _)| {
        let mut kit = libretrv_content::dungeon::Kit::clone(&rooms.list()[0]);
        kit.name = format!("shrine/{land}/recipe_room");
        kit
    });
    Kits::archive(lairs.to_vec(), Arc::clone(rooms.source()), &[])
}

/// A recipe lair's chest gives each looter its biome's Recipe, which teaches one of the biome's
/// recipes, and no pieces (wiki). The install's chest carries the tags `recipe` and
/// `recipe_event` alone and 0x4E f7 0. Before, its tags gave nothing.
#[test]
fn recipe_lair_gives_biome_recipe() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, LootSpec, Prefab, Prefabs, prefab_key};
    const LED: &str = "item/unlocker/recipe_block_led";
    let data = libretrv_world::data::Data::builtin();
    let chest = Prefab {
        path: prefab_key(data.prop_prefab(Prop::Chest(Biome::Highlands, KitClass::Recipe))),
        stats: Some(vec![0.0, 0.0, 3.0]),
        tags: vec!["recipe".into(), "recipe_event".into()],
        loot: Some(LootSpec {
            count: 0.0,
            ..LAIR_LOOT
        }),
        ..Default::default()
    };
    let stack = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let recipes = RECIPES.map(|(.., recipe)| stack(recipe));
    let items = ItemCatalog::from_items(recipes.into_iter().chain([stack(LED)]).collect());
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let content = Arc::new(content.with_items(items));
    let (mut t, _, _, (_, at), now) = chest_world_of(content, 1, recipe_kits);
    step(&mut t, [at[0] + 0.5, at[1], at[2]]);
    let mut told = Vec::new();
    for hit in 1..=3 {
        let at = now + Duration::from_millis(500 * hit);
        let swing = Strike::Swing { yaw: None };
        let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
        told.extend(to(&struck.unwrap().events, 1));
    }
    let mut given = Vec::new();
    let mut broken = None;
    for event in &told {
        match event {
            WorldEvent::LootSpawned(cube) => panic!("a piece: {cube:?}"),
            WorldEvent::LootCollected(cube) => given.push((cube.prefab.as_str(), cube.count)),
            WorldEvent::ChestBroken { biome, .. } => broken = *biome,
            _ => {}
        }
    }
    let biome = broken.expect("a recipe lair's chest of a biome");
    let (.., recipe) = RECIPES.iter().find(|(of, ..)| *of == biome).unwrap();
    assert!(given.contains(&(recipe, 1)), "{biome:?}: {given:?}");
    let others = given.iter().filter(|&&(item, _)| item != *recipe);
    assert!(others.clone().all(|&(item, _)| item == LED), "{given:?}");
}

/// A zone-9 lair chest gives Astral Echoes one time in about 20, one stack of 20 to 35, as a zone-2
/// one does. It also gives its three Glim and, nearly always, 2 to 4 Delve Key Fragments.
#[test]
fn zone_9_chest_drops_echoes() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    const ECHOES: &str = "item/currency/progression/progression_essence";
    const GLIM: &str = "item/crafting/warpseed";
    const FRAGMENT: &str = "item/crafting/delvekey_01_fragment";
    let (tables, content) = (LootTags::builtin(), content());
    let tags = ["lairchest", "astralechoesdrop"].map(String::from);
    for zone in [9, 2] {
        let (mut echoes, mut fragments) = (0, 0);
        for seed in 0..4_000 {
            let drawn = tables.roll(&tags, RollAt::new(0, zone), seed, &content);
            let count =
                |item: &'static str| (drawn.items.iter()).filter(move |stack| stack.prefab == item);
            for stack in count(ECHOES) {
                assert!((20..=35).contains(&stack.count), "{stack:?}");
                echoes += 1;
            }
            assert_eq!(count(GLIM).count(), 3);
            for stack in count(FRAGMENT) {
                assert!((2..=4).contains(&stack.count), "{stack:?}");
                fragments += 1;
            }
        }
        assert!(
            (140..=260).contains(&echoes),
            "zone {zone}: {echoes} of 4,000"
        );
        assert!(fragments > 3_800, "zone {zone}: {fragments} of 4,000");
    }
}

/// The world bosses' bundle (data/loot_tags.yaml `worldboss`) holds in the Drowned World alone, by
/// the ground where its boss fell. On its open grounds it is Glim, Delve Key Fragments, a gem box
/// and Mana Maximizers. On the dragon lairs' ground it is the Mana Maximizers alone (captured in
/// c6, the sea dragon's). In any other world it is nothing.
#[test]
fn world_boss_bundle_by_ground() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    const MANA: &str = "item/unlocker/mysticism/mana_expansion";
    let (tables, content) = (LootTags::builtin(), content());
    let tags = ["worldboss".to_owned()];
    let given = |biome: Option<Biome>| {
        let mut at = RollAt::new(0, 12);
        at.biome = biome;
        let drawn = tables.roll(&tags, at, 7, &content);
        let mut items: Vec<String> = drawn.items.into_iter().map(|stack| stack.prefab).collect();
        items.sort_unstable();
        items
    };
    assert_eq!(given(Some(Biome::FloodDragonlair)), [MANA]);
    let open = given(Some(Biome::FloodOcean));
    assert_eq!(open.len(), 4, "{open:?}");
    assert!(open.iter().any(|item| item == MANA), "{open:?}");
    assert!(given(Some(Biome::Highlands)).is_empty());
    assert!(given(None).is_empty());
}

/// A Cursed Skylands world boss rolls its world's table, `LootTable_World_Curselands` (its
/// scenario's, data/loot_tags.yaml `table`), beside lairchest's: 4 or 5 Glim, 2 or 3 Mana
/// Maximizers and an E.G.G.
#[test]
fn skylands_boss_rolls_curselands() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    use libretrv_world::worlds::WorldKey;
    use libretrv_world::worlds::adventure2::{DROWNED, SKYLANDS};
    const GLIM: &str = "item/crafting/warpseed";
    const MANA: &str = "item/unlocker/mysticism/mana_expansion";
    const EGG: &str = "item/dragon/egg/atmos_notrade_fragment";
    let (tables, content) = (LootTags::builtin(), content());
    // The tags the Skylands' promotion gives a world boss (its scenario's worldnpctags).
    let skylands = WorldKey::of(SKYLANDS).unwrap().file();
    let tags = &skylands.scenario.npc_tags.as_ref().unwrap().tags;
    let given = |world: Option<&str>, seed: u64| {
        let mut at = RollAt::new(0, 8);
        at.world = world;
        let drawn = tables.roll(tags, at, seed, &content);
        [GLIM, MANA, EGG].map(|item| {
            let stacks = drawn.items.iter().filter(|stack| stack.prefab == item);
            stacks.map(|stack| stack.count).sum::<u32>()
        })
    };
    let mut eggs = 0;
    for seed in 0..2_000 {
        let [glim, mana, egg] = given(Some(SKYLANDS), seed);
        assert!(
            (4..=5).contains(&glim) && (2..=3).contains(&mana),
            "{glim} {mana}"
        );
        eggs += egg;
        for world in [Some(DROWNED), None] {
            assert_eq!(given(world, seed), [3, 0, 0], "{world:?}");
        }
    }
    assert!((1_800..=2_200).contains(&eggs), "{eggs} of 2,000 kills");
}

/// A lair chest's flux rocks come at the official small-chest rates at zones 9 and 2. That's a
/// Flux Crystal 10 %, a Relic and an Artifact 2 % each. Its `chaoschestdrop` gives no Chaos
/// Chest at either, though the official rate is 7 % at zones 4 and up.
#[test]
fn lair_chest_flux_rates() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    const CHAOS: &str = "item/lootbox/chaoschest_notrade";
    let (tables, content) = (LootTags::builtin(), content());
    let tags = [
        "chaoschestdrop",
        "fluxrockcommon",
        "fluxrockuncommon",
        "fluxrockrare",
    ];
    let tags = tags.map(String::from);
    let items = [
        CHAOS,
        "item/fluxrock_01",
        "item/fluxrock_02",
        "item/fluxrock_03",
    ];
    for (zone, bands) in [
        (9, [0..=0, 300..=500, 30..=130, 30..=130]),
        (2, [0..=0, 300..=500, 30..=130, 30..=130]),
    ] {
        let mut counts = [0u32; 4];
        for seed in 0..4_000 {
            let drawn = tables.roll(&tags, RollAt::new(0, zone), seed, &content);
            for stack in &drawn.items {
                if let Some(at) = items.iter().position(|item| *item == stack.prefab) {
                    counts[at] += 1;
                }
            }
        }
        let kept = (0..4).all(|at| bands[at].contains(&counts[at]));
        assert!(kept, "zone {zone}: {counts:?} of 4,000");
    }
}

/// Magic Find raises a dropped piece past its zone's draw. At zone 8, whose row draws Legendary
/// alone, a looter of a huge Magic Find gets pieces raised one or more rarities. They never go
/// past the row's Shadow 5. Each raised piece's cube carries the find's particles and sound and
/// comes right after the owner's `MagicFindTriggered`. An unraised piece has neither.
#[test]
fn magic_find_raises_rarity() {
    use libretrv_content::tables::{Equip, Gear, ItemCatalog, ItemDef, Modifier, Prefab, Prefabs};
    use libretrv_content::tables::{item_rarity, item_type, prefab_key, slot_type};
    use libretrv_world::drops::{MAGIC_FIND_PARTICLES, MAGIC_FIND_SOUND, MAGIC_FIND_STAT};
    use libretrv_world::stats::Granted;
    let data = libretrv_world::data::Data::builtin();
    let chest = Prefab {
        path: prefab_key(data.prop_prefab(LAIR_CHEST)),
        stats: Some(vec![0.0, 0.0, 3.0]),
        loot: Some(LAIR_LOOT),
        ..Default::default()
    };
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let content = Arc::unwrap_or_clone(content()).with_prefabs(Prefabs::from_prefabs([chest]));
    let content = Arc::new(content.with_items(ItemCatalog::from_items(vec![hat])));
    let lucky = Modifier {
        stat: MAGIC_FIND_STAT as i64,
        op: 1,
        amount: 1_000_000.0,
        label: "zq".into(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let mut raised = 0;
    for _ in 0..3 {
        let (mut t, _, alice, (_, at), now) = chest_world_of(Arc::clone(&content), 8, kits);
        let granted = t
            .registry
            .set_granted(SessionId(1), Granted::Patron, vec![lucky.clone()]);
        granted.unwrap();
        step(&mut t, [at[0] + 0.5, at[1], at[2]]);
        let mut told = Vec::new();
        for hit in 1..=3 {
            let at = now + Duration::from_millis(500 * hit);
            let swing = Strike::Swing { yaw: None };
            let struck = t.registry.strike(SessionId(1), swing, None, at, &everyone);
            told.extend(to(&struck.unwrap().events, 1));
        }
        let mut pieces = 0;
        for (place, event) in told.iter().enumerate() {
            let WorldEvent::LootSpawned(cube) = event else {
                continue;
            };
            let libretrv_world::ItemData::Gear(gear) = &cube.data else {
                continue;
            };
            pieces += 1;
            let found = gear.rarity > item_rarity::LEGENDARY;
            assert!(gear.rarity <= item_rarity::SHADOW5, "{gear:?}");
            let fx = (cube.particles.as_str(), cube.sound.as_str());
            let said =
                place > 0 && told[place - 1] == WorldEvent::MagicFindTriggered { player: alice };
            if found {
                assert_eq!(fx, (MAGIC_FIND_PARTICLES, MAGIC_FIND_SOUND));
                assert!(said, "the line right before the raised piece");
                raised += 1;
            } else {
                assert_eq!(fx, ("", ""));
                assert!(!said);
            }
        }
        assert_eq!(pieces, 2);
        let lines = told.iter().filter(
            |event| matches!(event, WorldEvent::MagicFindTriggered { player } if *player == alice),
        );
        assert!(lines.count() <= 2);
    }
    assert!(raised > 0, "no piece of six raised at the most chance");
}
