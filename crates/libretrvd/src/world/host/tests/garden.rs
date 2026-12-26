//! Gardening.

use super::*;

#[test]
fn seed_plant_return_and_keep() {
    let (qubbage, shroom) = ("item/plantseed/zq_qubbage", "item/plantseed/zq_shroom");
    let mut f = garden_fixture(seeds(&[qubbage, shroom]), &Default::default(), [96, 64]);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = [(qubbage, 2), (shroom, 1), (STATION_ITEM, 1)];
    let held = held.map(|(seed, n)| libretrv_world::ItemStack::new(seed, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    let granted = host.grant_items(store, server, "test", alice, &held, "test");
    granted.unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let held = |f: &Fixture, seed| {
        let registry = f.host.registry();
        registry.inventory(SessionId(1)).unwrap().count_of(seed)
    };
    let now = Instant::now();
    let build = |f: &mut Fixture, request| f.host.build(&mut f.store, SessionId(1), request, now);
    let plant = |pos, seed: &str| BuildRequest::Place {
        pos,
        item: seed.as_bytes().to_vec().into(),
        to: None,
        tool: 0,
    };
    let (cabbage, spore, open) = ([100, 41, 66], [102, 41, 66], [100, 41, 62]);
    // Outside a lot of its own a seed is refused, and the planter gets the cell back.
    build(&mut f, plant(open, qubbage));
    assert_eq!(planted(&mut f, 1)[&open], (0, None));
    assert_eq!(held(&f, qubbage), 2);

    // In its own ready lot each seed is a sprout carrying the seed's body, one seed spent.
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    let raised = || Instant::now() + Duration::from_secs(30);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    planted(&mut f, 1);
    build(&mut f, plant(cabbage, qubbage));
    build(&mut f, plant(spore, shroom));
    let shown = planted(&mut f, 1);
    assert_eq!(shown[&cabbage], (62, Some(seed_body(qubbage))));
    assert_eq!(shown[&spore], (62, Some(seed_body(shroom))));
    assert_eq!((held(&f, qubbage), held(&f, shroom)), (1, 0));
    let (pos, item, orientation) = ([104, 41, 70], STATION_ITEM.as_bytes().into(), 0);
    let station = BuildRequest::PlaceObject {
        pos,
        item,
        orientation,
        tilt: 0,
    };
    build(&mut f, station);

    // The block tool takes the spore's sprout: its seed comes back, with no cube.
    drain(&mut to_alice);
    build(&mut f, BuildRequest::Destroy { pos: spore });
    assert_eq!(planted(&mut f, 1)[&spore], (0, None));
    assert_eq!(held(&f, shroom), 1);
    let spawn = |m: &RawMessage| m.type_id == wire::WorldSpawnEntity::TYPE_ID;
    assert!(!drain(&mut to_alice).iter().any(spawn));

    // Picked up and claimed again, the cabbage's sprout comes back with its body, in its block
    // change and in the lot's column as its cell's block entity.
    let removed = f.host.remove_cornerstone(&mut f.store, SessionId(1));
    removed.unwrap();
    let (garden, standing) = f.host.registry().garden_of(&mut f.store, alice).unwrap();
    let counted: Vec<_> = garden.iter().map(|entry| entry.counted()).collect();
    assert_eq!((counted, standing), (vec![(qubbage, "sprout")], false));
    planted(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let shown = planted(&mut f, 1);
    assert_eq!(shown[&cabbage], (62, Some(seed_body(qubbage))));
    assert!(!shown.contains_key(&spore));
    let (_, column) = decoded_column(&instance_column(&f, (96, 64), false)).unwrap();
    let (pos, body) = ([4, 9, 2], seed_body(qubbage));
    let record = libretrv_content::kiwi::BlockEntityRecord { pos, body };
    assert_eq!(column.chunks[2].records().unwrap().block_entities, [record]);

    // trvd reads each element of the save's fixtures column as a fixture, which needs
    // a path, a cell and a turn, and drops what is none (`fixtures_of`): it keeps the station
    // and drops the cabbage's sprout.
    let saved = f.store.cornerstones().latest(alice, 0).unwrap().unwrap();
    let elements = saved.fixtures.unwrap();
    let fixture = |element: &serde_json::Value| {
        ["path", "cell", "turn"].map(|key| element.get(key).is_some())
    };
    let read: Vec<_> = elements.as_array().unwrap().iter().map(fixture).collect();
    assert_eq!(read, [[true; 3], [false; 3]]);
}

/// A sprout grows under a roof on the wall clock and catches up at a claim.
#[test]
fn sprout_grows_under_roof() {
    use libretrv_content::tables::{
        Outcome, PlaceableItem, PlaceableItems, PlacementMaterial, Sprout, profession,
    };
    use libretrv_entity::Val;
    use libretrv_world::adventure::PLANT_BODY;
    const HOUR: i64 = 3_600_000;
    let (spore, mushroom) = ("item/plantseed/zq_spore", "plant/zq_mushroom");
    let (grass, gumdrop) = ("item/plantseed/zq_grass", "item/plantseed/zq_gumdrop");
    let deco = "placeable/block/smalldeco/zq_gumdrop_01";
    // The mushroom is a resource plant (kind 63) carrying a body of its own, growing in the dark;
    // the grass grows a cell, the gumdrop a decoration, in the open.
    let mut plants = seeds(&[spore, mushroom, grass, gumdrop]);
    plants.items[1].kind = 63;
    let sprout = |seed: &str, light, cell, path: &str| Sprout {
        seed: seed.to_owned(),
        seconds: 3_600,
        outcomes: vec![Outcome {
            light,
            cell,
            path: path.to_owned(),
            weight: 1.0,
        }],
    };
    plants.sprouts = vec![
        sprout(spore, [0, 4], Vec::new(), mushroom),
        sprout(grass, [8, 15], vec![8, 0, 3], ""),
        sprout(gumdrop, [8, 15], vec![0, 0, 0], deco),
    ];
    let material = PlacementMaterial {
        block_type: 34,
        flags: 0,
        value: 26,
    };
    let (path, places) = (deco.to_owned(), None);
    let items = vec![PlaceableItem {
        path,
        material,
        places,
        record: Vec::new(),
    }];
    let mut f = garden_fixture(plants, &PlaceableItems { items }, [96, 64]);
    let start = 1_793_793_600_000;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, start);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = [(spore, 4), (grass, 1), (gumdrop, 1), (PLAZA_ITEM, 2)];
    let held = held.map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(store, server, "test", alice, &held, "test")
        .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    let raised = || Instant::now() + Duration::from_secs(30);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let put = |f: &mut Fixture, pos, item: &str| {
        let item = item.as_bytes().to_vec().into();
        let place = BuildRequest::Place {
            pos,
            item,
            to: None,
            tool: 0,
        };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    };
    let (covered, open, later, fresh) =
        ([100, 41, 66], [102, 41, 66], [104, 41, 66], [100, 42, 66]);
    let (tuft, candy) = ([106, 41, 70], [108, 41, 70]);
    put(&mut f, [100, 43, 66], PLAZA_ITEM);
    put(&mut f, [104, 43, 66], PLAZA_ITEM);
    put(&mut f, covered, spore);
    put(&mut f, open, spore);
    put(&mut f, tuft, grass);
    put(&mut f, candy, gumdrop);
    planted(&mut f, 1);

    // An hour on, the covered sprout is the mushroom with its body, the open one still a sprout,
    // and the grass and the gumdrop are model cells carrying the empty body, in the lot's column
    // too.
    let grown = (63, Some(seed_body(mushroom)));
    clock(&mut f, start + HOUR + 10_000);
    f.host.think(&mut f.store, raised());
    let shown = planted(&mut f, 1);
    assert_eq!(
        (shown.get(&covered), shown.get(&open)),
        (Some(&grown), None)
    );
    let model = |kind| (kind, Some(PLANT_BODY.to_vec()));
    assert_eq!((&shown[&tuft], &shown[&candy]), (&model(8), &model(34)));
    let (_, column) = decoded_column(&instance_column(&f, (96, 64), false)).unwrap();
    let records = column.chunks[2].records().unwrap().block_entities;
    for pos in [[10, 9, 6], [12, 9, 6]] {
        let body = PLANT_BODY.to_vec();
        let record = libretrv_content::kiwi::BlockEntityRecord { pos, body };
        assert!(records.contains(&record), "{pos:?}");
    }

    // One planted now, picked up and claimed an hour later, rises grown in its first layer.
    put(&mut f, later, spore);
    f.host
        .remove_cornerstone(&mut f.store, SessionId(1))
        .unwrap();
    clock(&mut f, start + 2 * HOUR + 20_000);
    planted(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let raise = changes(&mut f, 1);
    let of = |pos| -> Vec<_> {
        let at = raise.iter().filter(|(at, _)| *at == pos);
        at.map(|(_, shown)| shown.clone()).collect()
    };
    assert_eq!(of(later), std::slice::from_ref(&grown));
    assert_eq!(of(open), [(62, Some(seed_body(spore)))]);

    // `garden.age` grows a fresh covered sprout at the next sweep; `crafting.skill` is told at
    // once. Both are audited.
    put(&mut f, fresh, spore);
    planted(&mut f, 1);
    let aged = f.host.age_garden(&mut f.store, Actor::server(), alice, 1);
    assert_eq!(aged.unwrap(), 6);
    f.host
        .think(&mut f.store, raised() + Duration::from_secs(2));
    assert_eq!(planted(&mut f, 1).get(&fresh), Some(&grown));
    drain(&mut to_alice);
    let skill = (profession::GARDENING, 150);
    let set = f
        .host
        .set_crafting_skill(&mut f.store, Actor::server(), alice, skill);
    assert!(set.unwrap());
    let skills = Val::List([150, 0, 0, 0, 0, 0, 0].map(Val::Int).to_vec());
    let told = drain(&mut to_alice);
    assert_eq!(crafting_fields(told.last().unwrap()), [(13, skills)]);
    for action in ["garden.age", "crafting.skill"] {
        assert_eq!(f.store.audit().tail(1, Some(action)).unwrap().len(), 1);
    }
}

/// A garden plant's body as trvd shows it, in the captures' forms: [`UPKEEP`], its entity
/// and plant, then the grow start, shared, the stamp, the tag and count (`tag`) and the extra
/// seconds.
fn plant_body(entity: u64, plant: &str, times: [i64; 2], tag: (&str, u64)) -> Vec<u8> {
    use libretrv_content::binfab::{Field, Object, Value, encode_sections};
    let field = |number, value| Field { number, value };
    let ms = |t: i64| Value::Fixed64(t as u64);
    let (upkeep, plant) = (
        Value::Bytes(UPKEEP.as_bytes()),
        Value::Bytes(plant.as_bytes()),
    );
    let s0 = vec![
        field(0, upkeep),
        field(1, Value::Fixed64(entity)),
        field(2, plant),
    ];
    let s1 = vec![
        field(0, ms(times[0])),
        field(1, Value::Varint(2)),
        field(2, ms(times[1])),
        field(3, Value::Bytes(tag.0.as_bytes())),
        field(4, Value::Varint(tag.1 * 2)),
        field(5, Value::Fixed32(0)),
    ];
    encode_sections(&[Object { fields: s0 }, Object { fields: s1 }])
}

/// A garden plant rolls and withers on the wall clock and shows its state everywhere.
#[test]
fn plant_rolls_withers_shows_state() {
    use libretrv_content::tables::{GardenPlant, Outcome, Period, Sprout};
    use libretrv_world::{BlockPos, PlotSpec};
    const HOUR: i64 = 3_600_000;
    let (seed, cabbage) = ("item/plantseed/zq_cabbage", "plant/zq_cabbage");
    let (tome, chest) = ("item/plantseed/zq_tome", "plant/zq_chest");
    let mut plants = seeds(&[seed, tome, cabbage, chest]);
    for item in &mut plants.items[2..] {
        item.kind = 64;
        item.body = plant_template();
    }
    let sprout = |(seed, plant): (&str, &str)| Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![Outcome {
            light: [8, 15],
            cell: Vec::new(),
            path: plant.to_owned(),
            weight: 1.0,
        }],
    };
    plants.sprouts = [(seed, cabbage), (tome, chest)].map(sprout).to_vec();
    let row = |(plant, period, lifetime): (&str, Period, f32)| GardenPlant {
        plant: plant.to_owned(),
        period: Some(period),
        waterings: 2,
        again: 1,
        lifetime,
        harvest: vec![("harvesting_zq".to_owned(), 1.0)],
        single: false,
    };
    let rows = [(cabbage, Period::Daily, 7.0), (chest, Period::TwoDay, 4.0)];
    plants.gardens = rows.map(row).to_vec();
    let origin = [96, 64];
    // The hub streams its columns, as trvd's does: the lot's comes to whoever comes near.
    let settings = Some(MapStreamSettings { radius: 64 });
    let placeable = &Default::default();
    let mut f = garden_fixture_with(plants, placeable, origin, Vec::new(), Vec::new(), settings);
    // 2026-11-08, Unix day 20,765, odd.
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, day + 12 * HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let held = [(seed, 2), (tome, 1)].map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(store, server, "test", alice, &held, "test")
        .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let plot = f
        .host
        .registry()
        .instance(f.hub)
        .unwrap()
        .plots()
        .next()
        .unwrap()
        .id;
    let raised = || Instant::now() + Duration::from_secs(30);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, raised());
    let (a, b, c) = ([100, 41, 66], [102, 41, 66], [104, 41, 66]);
    for (pos, item) in [(a, seed), (b, seed), (c, tome)] {
        let item = item.as_bytes().to_vec().into();
        let place = BuildRequest::Place {
            pos,
            item,
            to: None,
            tool: 0,
        };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    }
    let (garden, _) = f.host.registry().garden_of(&mut f.store, alice).unwrap();
    let grow = garden[0].planted + 4 * HOUR;
    seen(&mut f, 1);
    drain(&mut to_alice);

    // At 16:00 each is a garden plant, spawned and shown with its upkeep entity's id.
    clock(&mut f, day + 16 * HOUR + 10_000);
    f.host.think(&mut f.store, raised());
    let spawns = drain(&mut to_alice);
    let upkept = |spawns: &[RawMessage], cell| {
        let id = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.entity_id;
        let at =
            |m: &&RawMessage| Some(**m == protocol::placed_object_spawn(id(m)?, UPKEEP, cell, 0));
        spawns
            .iter()
            .find(|m| at(m) == Some(true))
            .and_then(id)
            .unwrap()
    };
    let shown = seen(&mut f, 1);
    let stamp = day + 11 * HOUR - 1000;
    let body = plant_body(upkept(&spawns, a), cabbage, [grow, stamp], ("", 0));
    assert!(shown.contains(&Seen::Cell(a, 64, 0x1080_0000)), "{shown:?}");
    assert!(shown.contains(&Seen::Body(a, body)));
    let tome_grow = garden[2].planted + 4 * HOUR;
    let (chest_id, even) = (upkept(&spawns, c), day - 24 * HOUR + 11 * HOUR - 1000);
    let body = plant_body(chest_id, chest, [tome_grow, even], ("", 0));
    assert!(shown.contains(&Seen::Body(c, body)));
    assert!(!shown.iter().any(|seen| matches!(seen, Seen::Stage(..))));

    // Picked up, its upkeep entities go; saved watered at 17:00 and harvested, they rise so.
    let (id_a, id_b) = (upkept(&spawns, a), upkept(&spawns, b));
    let entities = [(a, id_a), (b, id_b), (c, chest_id)];
    f.host
        .remove_cornerstone(&mut f.store, SessionId(1))
        .unwrap();
    let gone = drain(&mut to_alice);
    for (cell, id) in entities {
        let at = protocol::placed_object_position(cell);
        assert!(gone.contains(&protocol::object_despawn(id, at)), "{cell:?}");
    }
    let spec = PlotSpec {
        origin,
        floor: 41,
        facing: 0,
    };
    let lot = |[x, y, z]: [i32; 3]| serde_json::json!(spec.local_of(BlockPos::new(x, y, z)));
    let saved = f.store.cornerstones().latest(alice, 0).unwrap().unwrap();
    let mut elements = saved.fixtures.unwrap();
    for element in elements.as_array_mut().unwrap() {
        let garden = &mut element["garden"];
        if garden["cell"] == lot(a) {
            garden["tending"]["count"] = 2.into();
            garden["tending"]["stamp"] = (day + 17 * HOUR).into();
        } else if garden["cell"] == lot(b) {
            garden["tending"]["again"] = true.into();
        }
    }
    let blob = &saved.voxel_blob;
    let resaved = f
        .store
        .cornerstones()
        .save(alice, 0, None, blob, Some(&elements));
    resaved.unwrap();
    clock(&mut f, day + 18 * HOUR);
    seen(&mut f, 1);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    // The claim's upkeep entities come in one world frame.
    let upkeeps = |told: &[RawMessage]| -> Vec<RawMessage> {
        let path = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.asset_path;
        let of = |m: &&RawMessage| path(m).as_deref() == Some(UPKEEP);
        told.iter().filter(of).cloned().collect()
    };
    let framed: Vec<Vec<RawMessage>> = (drain_frames(&mut to_alice).iter())
        .map(|frame| upkeeps(frame))
        .filter(|spawned| !spawned.is_empty())
        .collect();
    assert_eq!(framed.iter().map(Vec::len).collect::<Vec<_>>(), [3]);
    let spawns = framed.concat();
    f.host.think(&mut f.store, raised());
    let shown = seen(&mut f, 1);
    let cell_at = shown
        .iter()
        .position(|s| *s == Seen::Cell(a, 64, 0x1081_0000));
    let stage_at = shown.iter().position(|s| *s == Seen::Stage(a, 1));
    assert!(cell_at.unwrap() < stage_at.unwrap(), "{shown:?}");
    assert!(shown.contains(&Seen::Cell(b, 64, 0x1090_0000)));
    assert!(
        !shown
            .iter()
            .any(|s| matches!(s, Seen::Stage(at, _) if *at == b))
    );

    // At the next 11:00 the watered one rolls: its body alone, with its tag, then stage 2.
    clock(&mut f, day + 35 * HOUR);
    f.host.think(&mut f.store, raised());
    let shown = seen(&mut f, 1);
    assert!(
        !shown.iter().any(|s| matches!(s, Seen::Cell(..))),
        "{shown:?}"
    );
    let Some(Seen::Body(at, rolled)) = shown.first() else {
        panic!("{shown:?}");
    };
    // Its stamp is the sweep's time, half a minute on.
    let doc = libretrv_content::binfab::parse_sections(rolled);
    let Some(libretrv_content::binfab::Value::Fixed64(now)) = doc.sections[1].get(2) else {
        panic!("{doc}");
    };
    assert!((30_000..31_000).contains(&(*now as i64 - day - 35 * HOUR)));
    let (times, tag) = ([grow, *now as i64], ("harvesting_zq", 2));
    let body = plant_body(upkept(&spawns, a), cabbage, times, tag);
    assert_eq!((*at, rolled), (a, &body));
    assert_eq!(shown[1..], [Seen::Stage(a, 2)]);

    // Seven days after they grew both wither; a newcomer gets them so, with their entities.
    clock(&mut f, grow + 7 * 24 * HOUR + 1000);
    f.host.think(&mut f.store, raised());
    let shown = seen(&mut f, 1);
    assert!(shown.contains(&Seen::Stage(a, 3)) && shown.contains(&Seen::Stage(b, 3)));
    let bob = f.account("Bob");
    let (mut to_bob, direct) = f.join(2, bob, 42);
    let mut streamed = Vec::new();
    for _ in 0..3 {
        f.step(2, [40.0, 0.0, 0.0]);
        streamed.extend(drain_frames(f.maps.get_mut(&2).unwrap()));
    }
    assert_eq!(upkeeps(&[direct, drain(&mut to_bob)].concat()), spawns);
    let (columns, _) = columns_and_edits(streamed);
    let lot = columns.iter().find(|(at, _)| *at == (96, 64));
    let data = |pos| column_cell(&lot.unwrap().1, pos).unwrap().data;
    assert_eq!((data(a), data(b)), (0x1083_0000, 0x1093_0000));
}

/// A mount, a can, a golden can and the Insta-Grower tend the own garden.
#[test]
fn tools_tend_own_garden() {
    use libretrv_content::tables::{
        Filter, Finder, GardenPlant, Gardening, InstaGrower, ItemDef, MeleeShape, Outcome, Period,
        Prefab, Sprout, Upkeep, WateringCan,
    };
    const HOUR: i64 = 3_600_000;
    const WATERER: &str = "abilities/zq/waterer";
    const MOUNT: &str = "collections/mount/zqsynthetic_1";
    let (seed, cabbage) = ("item/plantseed/zq_cabbage", "plant/zq_cabbage");
    let (can, golden) = ("item/gardening/zq_can", "item/gardening/zq_golden");
    let grower = "item/consumable/zq_grower";
    let mut plants = seeds(&[seed, cabbage]);
    plants.items[1].kind = 64;
    plants.items[1].body = plant_template();
    plants.sprouts = vec![Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![Outcome {
            light: [8, 15],
            cell: Vec::new(),
            path: cabbage.to_owned(),
            weight: 1.0,
        }],
    }];
    plants.gardens = vec![GardenPlant {
        plant: cabbage.to_owned(),
        period: Some(Period::Daily),
        waterings: 2,
        again: 1,
        lifetime: 7.0,
        harvest: vec![("harvesting_zq".to_owned(), 1.0)],
        single: false,
    }];
    plants.upkeep = vec![Upkeep {
        path: UPKEEP.to_owned(),
        waters: vec![(WATERER.to_owned(), 1), (can.to_owned(), 1)],
        fills: vec![golden.to_owned()],
        requirements: Vec::new(),
    }];
    let watering = |hold| WateringCan {
        hold,
        offset: [0.0; 3],
        size: [2.0, 1.0, 2.0],
        used_up: true,
    };
    let held = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let extra = vec![
        ItemDef {
            watering: Some(watering(3.0)),
            ..held(can)
        },
        ItemDef {
            watering: Some(watering(3.0)),
            ..held(golden)
        },
        ItemDef {
            insta_grower: Some(InstaGrower {
                hold: 3.0,
                radius: 9.0,
                kind: 62,
            }),
            ..held(grower)
        },
        ItemDef {
            riding_abilities: vec![WATERER.to_owned()],
            ..ItemDef::new(MOUNT)
        },
    ];
    // The tractor's riding ability: every half second its 2 * 1 * 2.5 box waters (forms).
    let waterer = Prefab {
        path: WATERER.to_owned(),
        gardening: Some(Gardening {
            period: 0.5,
            harvests: false,
        }),
        finder: Some(Box::new(Finder {
            count: -1,
            source: "Chunk".to_owned(),
            shape: Some(MeleeShape::Box {
                size: [2.0, 1.0, 2.5],
            }),
            bone: None,
            offset: [0.0, 0.5, -0.5],
            types: vec![39],
            everywhere: false,
            filter: Filter::default(),
            sort: String::new(),
            sort_types: Vec::new(),
        })),
        ..Prefab::default()
    };
    let origin = [96, 64];
    let prefabs = vec![waterer];
    let mut f = garden_fixture_with(plants, &Default::default(), origin, extra, prefabs, None);
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, day + 12 * HOUR);
    let alice = f.account("Alice");
    let (_to_alice, _) = f.join(1, alice, 41);
    let held = [(seed, 28), (can, 5), (golden, 1), (grower, 1)];
    let held = held.map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(store, server, "test", alice, &held, "test")
        .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    // Later and later, so that every think runs after the last.
    let later = |ms: u64| Instant::now() + Duration::from_millis(30_000 + ms);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, later(0));
    // Three 3x3s of the lot, cabbages at 16:00.
    let grid = |x: i32| -> Vec<[i32; 3]> {
        (70..73)
            .flat_map(|z| (x..x + 3).map(move |x| [x, 41, z]))
            .collect()
    };
    let plant = |f: &mut Fixture, pos: [i32; 3]| {
        let item = seed.as_bytes().to_vec().into();
        let place = BuildRequest::Place {
            pos,
            item,
            to: None,
            tool: 0,
        };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    };
    f.moved(1, [104.0, 41.0, 72.0]);
    let (a, b, c) = (grid(98), grid(103), grid(107));
    for &pos in a.iter().chain(&b).chain(&c) {
        plant(&mut f, pos);
    }
    clock(&mut f, day + 16 * HOUR);
    f.host.think(&mut f.store, later(1_000));
    seen(&mut f, 1);
    // What the bodies list 4 gave say of each plant's count, and the stages that followed.
    let count = |body: &[u8]| {
        let doc = libretrv_content::binfab::parse_sections(body);
        match doc.sections[1].get(4) {
            Some(libretrv_content::binfab::Value::Varint(n)) => *n / 2,
            other => panic!("{other:?}"),
        }
    };
    let watered = |shown: Vec<Seen>| -> (BTreeMap<[i32; 3], u64>, Vec<Seen>) {
        let (bodies, rest): (Vec<Seen>, Vec<Seen>) =
            (shown.into_iter()).partition(|seen| matches!(seen, Seen::Body(..)));
        let counted = bodies.into_iter().map(|seen| match seen {
            Seen::Body(at, body) => (at, count(&body)),
            _ => unreachable!(),
        });
        (counted.collect(), rest)
    };
    let all = |cells: &[[i32; 3]], n| cells.iter().map(|&at| (at, n)).collect();
    let cells = |at: &[[i32; 3]], word| -> Vec<Seen> {
        at.iter().map(|&at| Seen::Cell(at, 64, word)).collect()
    };

    // Riding across the first 3x3 waters each once, its cell and body; back again, nothing.
    let riding = |slot| crate::world::actions::Riding {
        slot,
        kind: 0,
        shown: slot,
        joins: true,
    };
    f.host.ride(&mut f.store, SessionId(1), riding(Some(12)));
    let ride = |f: &mut Fixture, x: f32, at: Instant| {
        let gate = TickGate::default();
        let mut tick = gate.tick(SessionId(1), &update([x, 41.0, 71.5])).unwrap();
        tick.arrived = at;
        f.host.tick(tick);
    };
    let t = later(2_000);
    ride(&mut f, 96.5, t);
    ride(&mut f, 101.5, t + Duration::from_millis(500));
    f.host.think(&mut f.store, later(3_000));
    assert_eq!(
        watered(seen(&mut f, 1)),
        (all(&a, 1), cells(&a, 0x1080_0000))
    );
    ride(&mut f, 96.5, t + Duration::from_millis(1_000));
    f.host.think(&mut f.store, later(4_000));
    assert_eq!(watered(seen(&mut f, 1)), (BTreeMap::new(), Vec::new()));
    f.host.ride(&mut f.store, SessionId(1), riding(None));

    // A can held standing mid-cell on the second's centre waters all nine; one can goes.
    let id = |f: &Fixture, path: &str| {
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == path);
        found.unwrap().2.item.id.0 as i64
    };
    let cans = |f: &Fixture, path: &str| {
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        held.count_of(path)
    };
    let hold = |f: &mut Fixture, path: &str, at: [f32; 3], counter: i64, then: u64| {
        f.moved(1, at);
        let item = id(f, path);
        f.host
            .world_interaction(&mut f.store, SessionId(1), item, counter);
        f.host.think(&mut f.store, later(then));
    };
    hold(&mut f, can, [104.5, 41.0, 71.5], 1, 5_000);
    assert_eq!(
        watered(seen(&mut f, 1)),
        (all(&b, 1), cells(&b, 0x1080_0000))
    );
    assert_eq!(cans(&f, can), 4);

    // On a cell corner, the 2x2 about it.
    hold(&mut f, can, [108.0, 41.0, 71.0], 2, 6_000);
    let corner = [[107, 41, 70], [108, 41, 70], [107, 41, 71], [108, 41, 71]];
    let shown = (all(&corner, 1), cells(&corner, 0x1080_0000));
    assert_eq!(watered(seen(&mut f, 1)), shown);
    assert_eq!(cans(&f, can), 3);

    // A hold its client ends before its 3 s waters nothing and keeps the can.
    f.moved(1, [108.5, 41.0, 71.5]);
    let item = id(&f, can);
    f.host
        .world_interaction(&mut f.store, SessionId(1), item, 3);
    f.host.end_key(&mut f.store, SessionId(1), 3);
    f.host.think(&mut f.store, later(7_000));
    assert_eq!(watered(seen(&mut f, 1)), (BTreeMap::new(), Vec::new()));
    assert_eq!(cans(&f, can), 3);

    // The golden can fills the first 3x3 within the period in one map frame: the nine stages 1
    // first, then one change of their cells and bodies.
    hold(&mut f, golden, [99.5, 41.0, 71.5], 4, 8_000);
    let frames = drain_frames(f.maps.get_mut(&1).unwrap());
    let [frame] = &frames[..] else {
        panic!("{} map frames", frames.len());
    };
    let types: Vec<u32> = frame.iter().map(|message| message.type_id).collect();
    let stage = wire::MapdataPlantStage::TYPE_ID;
    let change = wire::MapdataBlockChange::TYPE_ID;
    assert_eq!(types, [vec![stage; 9], vec![change]].concat());
    let mut shown: Vec<Seen> = a.iter().map(|&at| Seen::Stage(at, 1)).collect();
    shown.extend(cells(&a, 0x1081_0000));
    assert_eq!(watered(seen_in(frame.clone())), (all(&a, 2), shown));
    assert_eq!(cans(&f, golden), 0);

    // The Insta-Grower grows a sprout planted now, at once.
    let sprout = [104, 41, 76];
    f.moved(1, [104.0, 41.0, 72.0]);
    plant(&mut f, sprout);
    seen(&mut f, 1);
    hold(&mut f, grower, [104.5, 41.0, 75.5], 5, 9_000);
    let shown = seen(&mut f, 1);
    assert!(
        shown.contains(&Seen::Cell(sprout, 64, 0x1080_0000)),
        "{shown:?}"
    );
    assert_eq!(cans(&f, grower), 0);
}

/// A ready plant is harvested by its owner, and a grown mushroom broken gives its loot.
#[test]
fn ready_plant_harvest_and_mushroom_loot() {
    use libretrv_content::tables::{
        Filter, Finder, GardenPlant, Gardening, ItemDef, MeleeShape, Outcome, Param, Period,
        Prefab, Requirement, ResourcePlant, Sprout, Upkeep, WateringCan,
    };
    const HOUR: i64 = 3_600_000;
    const HARVESTER: &str = "abilities/zq/harvester";
    const MOUNT: &str = "collections/mount/zqsynthetic_1";
    // The install's produce, whose rows data/loot_tags.yaml holds.
    const CABBAGE: &str = "item/crafting/gardening/vegetable_cabbage";
    const CHUNK: &str = "item/crafting/mushroomparts";
    let (seed, cabbage) = ("item/plantseed/zq_cabbage", "plant/zq_cabbage");
    let (carrot_seed, carrot) = ("item/plantseed/zq_carrot", "plant/zq_carrot");
    let (spore, mushroom) = ("item/plantseed/zq_spore", "plant/zq_mushroom");
    let (flower_seed, flower) = ("item/plantseed/zq_flower", "plant/zq_flower");
    let (can, golden) = ("item/gardening/zq_can", "item/gardening/zq_golden");
    let mut plants = seeds(&[
        seed,
        carrot_seed,
        spore,
        flower_seed,
        cabbage,
        carrot,
        mushroom,
        flower,
    ]);
    for at in [4, 5, 7] {
        plants.items[at].kind = 64;
        plants.items[at].body = plant_template();
    }
    plants.items[6].kind = 63;
    let sprout = |(seed, plant, light): (&str, &str, [u32; 2])| Sprout {
        seed: seed.to_owned(),
        seconds: 14_400,
        outcomes: vec![Outcome {
            light,
            cell: Vec::new(),
            path: plant.to_owned(),
            weight: 1.0,
        }],
    };
    let grows = [
        (seed, cabbage, [8, 15]),
        (carrot_seed, carrot, [8, 15]),
        (spore, mushroom, [0, 4]),
        (flower_seed, flower, [8, 15]),
    ];
    plants.sprouts = grows.map(sprout).to_vec();
    let row = |(plant, tag, single, waterings): (&str, &str, bool, i64)| GardenPlant {
        plant: plant.to_owned(),
        period: Some(Period::Daily),
        waterings,
        again: if single || waterings == 0 { -1 } else { 1 },
        lifetime: 7.0,
        harvest: vec![(tag.to_owned(), 1.0)],
        single,
    };
    // The flower needs no water, as the install's biome plants.
    let rows = [
        (cabbage, "harvesting_vegetable_plant_cabbage", false, 2),
        (carrot, "harvesting_vegetable_plant_carrot", true, 2),
        (flower, "harvesting_zq_flower", false, 0),
    ];
    plants.gardens = rows.map(row).to_vec();
    plants.plants = vec![ResourcePlant {
        plant: mushroom.to_owned(),
        tag: "harvestingmushroomsmall".to_owned(),
    }];
    // The install's 0x1DE: setany(clubpermission 27, worldtype but Home).
    let node = |kind: &str, fields, children| Requirement {
        kind: kind.to_owned(),
        fields,
        children,
    };
    let club = node("clubpermission", vec![(0, Param::Int(27))], Vec::new());
    let world = node("worldtype", vec![(1, Param::Ints(vec![11]))], Vec::new());
    plants.upkeep = vec![Upkeep {
        path: UPKEEP.to_owned(),
        waters: vec![(can.to_owned(), 1)],
        fills: vec![golden.to_owned()],
        requirements: vec![node("setany", Vec::new(), vec![club, world])],
    }];
    let held = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let watering = WateringCan {
        hold: 3.0,
        offset: [0.0; 3],
        size: [2.0, 1.0, 2.0],
        used_up: true,
    };
    let mut extra = vec![
        ItemDef {
            watering: Some(watering),
            ..held(can)
        },
        ItemDef {
            watering: Some(watering),
            ..held(golden)
        },
        ItemDef {
            riding_abilities: vec![HARVESTER.to_owned()],
            ..ItemDef::new(MOUNT)
        },
    ];
    let compost = "item/crafting/gardening/compost_material_01";
    let produce = [
        CABBAGE,
        CHUNK,
        compost,
        "placeable/deco/gardening_deco_cabbage",
    ];
    extra.extend(produce.map(held));
    // The Horticultural Harvester's riding ability, the waterer's form harvesting (forms).
    let harvester = Prefab {
        path: HARVESTER.to_owned(),
        gardening: Some(Gardening {
            period: 0.5,
            harvests: true,
        }),
        finder: Some(Box::new(Finder {
            count: -1,
            source: "Chunk".to_owned(),
            shape: Some(MeleeShape::Box {
                size: [2.0, 1.0, 2.5],
            }),
            bone: None,
            offset: [0.0, 0.5, -0.5],
            types: vec![39],
            everywhere: false,
            filter: Filter::default(),
            sort: String::new(),
            sort_types: Vec::new(),
        })),
        ..Prefab::default()
    };
    let origin = [96, 64];
    let prefabs = vec![harvester];
    let mut f = garden_fixture_with(plants, &Default::default(), origin, extra, prefabs, None);
    let day = 20_765 * 24 * HOUR;
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, day + 12 * HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let granted = [
        (seed, 2),
        (carrot_seed, 1),
        (spore, 1),
        (flower_seed, 1),
        (can, 1),
        (golden, 1),
    ];
    let granted = granted.map(|(item, n)| libretrv_world::ItemStack::new(item, n));
    let roof = libretrv_world::ItemStack::new(PLAZA_ITEM, 1);
    let (host, store, server) = (&mut f.host, &mut f.store, Actor::server());
    host.grant_items(
        store,
        server,
        "test",
        alice,
        &[&granted[..], &[roof]].concat(),
        "test",
    )
    .unwrap();
    f.step(1, [40.0, 0.0, 0.0]);
    let instance = f.host.registry().instance(f.hub).unwrap();
    let plot = instance.plots().next().unwrap().id;
    let later = |ms: u64| Instant::now() + Duration::from_millis(30_000 + ms);
    f.host.claim_plot(&mut f.store, SessionId(1), plot).unwrap();
    f.host.think(&mut f.store, later(0));
    f.moved(1, [104.0, 41.0, 72.0]);
    let put = |f: &mut Fixture, pos, item: &str| {
        let item = item.as_bytes().to_vec().into();
        let place = BuildRequest::Place {
            pos,
            item,
            to: None,
            tool: 0,
        };
        f.host
            .build(&mut f.store, SessionId(1), place, Instant::now());
    };
    let (a, b, c, s) = ([100, 41, 70], [101, 41, 70], [102, 41, 70], [106, 41, 70]);
    let e = [104, 41, 70];
    put(&mut f, [106, 43, 70], PLAZA_ITEM);
    let planted = [(a, seed), (b, seed), (c, carrot_seed), (s, spore)];
    for (pos, item) in planted.into_iter().chain([(e, flower_seed)]) {
        put(&mut f, pos, item);
    }
    let id = |f: &Fixture, path: &str| {
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == path);
        found.unwrap().2.item.id.0 as i64
    };
    let hold = |f: &mut Fixture, path: &str, at: [f32; 3], counter: i64, then: u64| {
        f.moved(1, at);
        let item = id(f, path);
        f.host
            .world_interaction(&mut f.store, SessionId(1), item, counter);
        f.host.think(&mut f.store, later(then));
    };

    // Grown at 16:00, filled by the golden can, ready at the next 11:00: stage 2 each.
    clock(&mut f, day + 16 * HOUR);
    f.host.think(&mut f.store, later(1_000));
    let upkeep = |told: &[RawMessage], cell| {
        let id = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.entity_id;
        let spawn = |id| protocol::placed_object_spawn(id, UPKEEP, cell, 0);
        let at = |m: &&RawMessage| id(m).is_some_and(|id| **m == spawn(id));
        told.iter().find(at).and_then(id).unwrap()
    };
    let told = drain(&mut to_alice);
    let (id_a, id_c, id_e) = (upkeep(&told, a), upkeep(&told, c), upkeep(&told, e));
    // The cabbage's grow start, as its body went out.
    let mut bodies = seen(&mut f, 1).into_iter().filter_map(|seen| match seen {
        Seen::Body(at, body) if at == a => Some(body),
        _ => None,
    });
    let grown = bodies.next_back().unwrap();
    let doc = libretrv_content::binfab::parse_sections(&grown);
    let Some(libretrv_content::binfab::Value::Fixed64(grow)) = doc.sections[1].get(0) else {
        panic!("{doc}");
    };
    let grow = *grow as i64;
    hold(&mut f, golden, [101.5, 41.0, 70.5], 1, 5_000);
    clock(&mut f, day + 35 * HOUR);
    f.host.think(&mut f.store, later(6_000));
    let shown = seen(&mut f, 1);
    assert!(
        [a, b, c]
            .iter()
            .all(|&at| shown.contains(&Seen::Stage(at, 2))),
        "{shown:?}"
    );

    // Another player's use of the cabbage's upkeep entity is cancelled; nothing changes.
    let bob = f.account("Bob");
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_bob);
    drain(&mut to_alice);
    f.host
        .world_interaction(&mut f.store, SessionId(2), id_a as i64, 1);
    let cancelled = |told: Vec<RawMessage>| names(&told).contains(&"CancelInteractionRPC".into());
    assert!(cancelled(drain(&mut to_bob)));
    assert_eq!(seen(&mut f, 1), []);

    // The owner's use harvests it: its cell and body, stage 0, and a cabbage flying to it from
    // half a block over the cell's centre.
    f.host
        .world_interaction(&mut f.store, SessionId(1), id_a as i64, 2);
    let stamp = day + 35 * HOUR - 1000;
    let body = plant_body(id_a, cabbage, [grow, stamp], ("", 0));
    let harvested = vec![
        Seen::Cell(a, 64, 0x1090_0000),
        Seen::Body(a, body),
        Seen::Stage(a, 0),
    ];
    assert_eq!(seen(&mut f, 1), harvested);
    // The cubes, their counts left to data/loot_tags.yaml.
    let at = vec![100.5, 41.5, 70.5];
    let uncounted = |told: &[RawMessage]| {
        let cubes = cubes(told).into_iter();
        let cube = |(item, _, owner, collects, at)| (item, owner, collects, at);
        cubes.map(cube).collect::<Vec<_>>()
    };
    let cabbages = |told: &[RawMessage]| {
        let cubes = uncounted(told).into_iter();
        cubes.filter(|cube| cube.0 == CABBAGE).collect::<Vec<_>>()
    };
    let cube = (CABBAGE.to_owned(), 41, true, at);
    assert_eq!(cabbages(&drain(&mut to_alice)), [cube]);
    assert!(!cancelled(drain(&mut to_bob)));

    // A can waters it at once (the ready one beside it takes none): its stage, then its cell
    // (the again flag, state 1) and body.
    hold(&mut f, can, [100.5, 41.0, 70.5], 3, 7_000);
    let shown = seen(&mut f, 1);
    let [
        Seen::Stage(staged, 1),
        Seen::Cell(cell, 64, 0x1091_0000),
        Seen::Body(at, body),
    ] = &shown[..]
    else {
        panic!("{shown:?}");
    };
    let doc = libretrv_content::binfab::parse_sections(body);
    let count = doc.sections[1].get(4).and_then(|count| count.as_zigzag());
    assert_eq!((*staged, *cell, *at, count), (a, a, a, Some(1)));

    // The carrot gives its one harvest and withers.
    f.host
        .world_interaction(&mut f.store, SessionId(1), id_c as i64, 4);
    let shown = seen(&mut f, 1);
    assert!(shown.contains(&Seen::Cell(c, 64, 0x1083_0000)), "{shown:?}");
    assert_eq!(shown.last(), Some(&Seen::Stage(c, 3)));

    // The flower, needing no water, is fully watered once harvested (stage 1) and is not ready
    // again at the next sweep, only once the next period starts.
    f.host
        .world_interaction(&mut f.store, SessionId(1), id_e as i64, 5);
    assert_eq!(seen(&mut f, 1).last(), Some(&Seen::Stage(e, 1)));
    f.host.think(&mut f.store, later(8_000));
    let shown = seen(&mut f, 1);
    let again = |seen: &Seen| matches!(seen, Seen::Body(at, _) | Seen::Stage(at, _) if *at == e);
    assert!(!shown.iter().any(again), "{shown:?}");

    // Riding the harvester over the three harvests the ready one alone.
    let riding = crate::world::actions::Riding {
        slot: Some(12),
        kind: 0,
        shown: Some(12),
        joins: true,
    };
    f.host.ride(&mut f.store, SessionId(1), riding);
    drain(&mut to_alice);
    let mut tick = TickGate::default()
        .tick(SessionId(1), &update([101.5, 41.0, 70.5]))
        .unwrap();
    tick.arrived = later(9_000);
    f.host.tick(tick);
    let shown = seen(&mut f, 1);
    assert_eq!(
        shown.first(),
        Some(&Seen::Cell(b, 64, 0x1090_0000)),
        "{shown:?}"
    );
    assert_eq!(shown.last(), Some(&Seen::Stage(b, 0)));
    assert_eq!(cabbages(&drain(&mut to_alice)).len(), 1);

    // The grown mushroom, broken, gives its chunk at its cell's centre.
    let destroy = BuildRequest::Destroy { pos: s };
    f.host
        .build(&mut f.store, SessionId(1), destroy, Instant::now());
    let chunk = (CHUNK.to_owned(), 41, true, vec![106.5, 41.5, 70.5]);
    assert_eq!(uncounted(&drain(&mut to_alice)), [chunk]);
    let held = f.host.registry().inventory(SessionId(1)).unwrap();
    assert!(held.count_of(CHUNK) > 0);
}

/// A heap gives compost, a Bobble Pod breaks for seeds, and alchemy recipe 17 teaches Evolving.
#[test]
fn compost_bobble_seeds_and_alchemy() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, AtSpawn, DamageInfo, Effect, EffectBase, EffectDetail, GemTiers,
        HitClamp, InlineEffect, ItemCatalog, ItemDef, Lockbox, Prefab, Prefabs, Projectile,
        RandomEffect, Recipe, RecipeBook, Ring, SpawnPrefabs, Spawner, Thrower, UnlockRule,
        UseKind, lockbox_rule,
    };
    use libretrv_world::abilities::AbilityInput;
    use libretrv_world::ability_entities::ShotHit;
    use libretrv_world::lootbox::{Karma, LootboxBook, LootboxData};
    use libretrv_world::mobs::{CREATURE_KIND, TICK};
    use libretrv_world::{MobKind, Position, Rotation, Strike};
    const HEAP: &str = "item/lootbox/gardening_packed_compost_01";
    const COMPOST: &str = "item/crafting/gardening/concentrated_compost";
    const POD: &str = "item/consumable/gardening_popper_01";
    const BULLET: &str = "abilities/item/gardening_popper_01_projectile";
    const POP: &str = "abilities/item/gardening_popper_01_explosion";
    const DRAW: &str = "abilities/item/gardening_popper_01_spawn_random";
    const SPAWN: &str = "abilities/item/gardening_popper_01_spawn_normal";
    const BOBBLE: &str = "npc/blastflower_gardening_popper_01";
    const SEEDS: &str = "item/plantseed/vegetable_seed_";
    let base = EffectBase {
        world_check: true,
        duration: -1.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let effect = |path: &str, component, detail| Prefab {
        path: path.into(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base: base.clone(),
            detail,
        }),
        ..Prefab::default()
    };
    // The bullet's impact is a pop whose birth applies the draw of one spawn of a pod (forms).
    let bullet = Prefab {
        path: BULLET.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile::default())),
        spawner: Some(Box::new(Spawner {
            prefab: POP.into(),
            owned: [true, true],
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    let pop = Prefab {
        path: POP.into(),
        components: vec![0x2E, 0x140],
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "spawneffectseffect".into(),
                effects: vec![DRAW.into()],
                prefab: None,
            }],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let draw = RandomEffect {
        entries: vec![(SPAWN.into(), 919.0)],
        as_hit: true,
        field_2: true,
        unique: false,
    };
    let ring = Ring {
        radius: 0.0,
        velocity: [0.0; 3],
        offset: [0.0; 3],
    };
    let spawn = SpawnPrefabs {
        spawn_type: 1,
        rank: -1,
        place: "Ring".into(),
        ring: Some(ring),
        prefabs: vec![BOBBLE.into()],
        flags: [true, true, false, false, false, false],
        ..SpawnPrefabs::default()
    };
    // MaxHealth 20, the damage taken factors at 1 and 1 a hit (the install's pods), its
    // health (0x02) leaving the pod's chain unread, as the install's.
    let mut stats = vec![0.0; 47];
    (stats[2], stats[11], stats[12]) = (20.0, 1.0, 1.0);
    let bobble = Prefab {
        path: BOBBLE.into(),
        components: vec![0x02, 0x0E],
        kind: CREATURE_KIND,
        tags: ["blastflower_gardening_popper_01", "pinata_abuse_prevention"]
            .map(Into::into)
            .into(),
        stats: Some(stats),
        clamp: Some(HitClamp {
            share: -1.0,
            most: 1,
            least: 0,
        }),
        ..Prefab::default()
    };
    let throw = AbilityUse {
        path: POD.into(),
        components: vec![0x72],
        kind: UseKind::Thrower(Thrower {
            bullet: BULLET.into(),
            speed: 5.0,
            gravity: -20.0,
            consumes: true,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    };
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let tiers = ["common", "uncommon", "rare"].map(|t| format!("lockbox_gardening_compost_01_{t}"));
    let stack = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let heap = ItemDef {
        lockbox: Some(Box::new(Lockbox {
            rules: vec![free],
            tiers,
        })),
        ..stack(HEAP, "Items")
    };
    // Seventeen recipe items of the badge's tag, a recipe each, and the badge's recipe.
    let badge = &tuning().gardening;
    let tomes: Vec<String> = (1..=17).map(|n| format!("recipe_zq_tome_{n:02}")).collect();
    let tome = |key: &String| ItemDef {
        tags: vec![badge.badge_tag.clone()],
        teaches: vec![key.clone()],
        ..stack(&format!("item/recipe/{key}"), "Items")
    };
    let vegetables = "cabbage rainbowchard leek eggplant grape potato".split(' ');
    let vegetables = vegetables.map(|seed| stack(&format!("{SEEDS}{seed}"), "Building"));
    let mut items = vec![heap, stack(COMPOST, "Crafting"), stack(POD, "Items")];
    items.extend(vegetables.chain(tomes.iter().map(tome)));
    let items = ItemCatalog::from_items(items);
    let book = LootboxBook::load(&items, &GemTiers::default(), LootboxData::builtin());
    let recipe = |id: &String| Recipe {
        id: id.clone(),
        needs_unlock: true,
        ..Recipe::default()
    };
    let recipes = tomes.iter().chain([&badge.badge_recipe]).map(recipe);
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = [
        bullet,
        pop,
        effect(DRAW, 0x226, EffectDetail::Random(draw)),
        effect(SPAWN, 0x11A, EffectDetail::Spawn(spawn)),
        bobble.clone(),
    ];
    // Over the roster's stand-ins.
    content.prefabs =
        Prefabs::from_prefabs(prefabs.into_iter().chain(content.prefabs.iter().cloned()));
    content.abilities = AbilityUses::from_uses([throw]).with_readiness(&content.prefabs);
    // The engine runs the throw as a piñata's (`Instance::bears_pinata`), not as a ready chain.
    assert!(!content.abilities.engine_ready(POD));
    let c = &content;
    let roster = c.data.roster().find(|(_, mob)| mob.prefab == BOBBLE);
    let (id, mob) = roster.unwrap();
    let tables = (&c.attacks, &c.swings, &c.keys, &c.shots);
    let kind = MobKind::of(mob, &bobble, &c.prefabs, tables, &c.data);
    content.mob_kinds.insert(id, kind);
    content.recipes = RecipeBook::from_recipes(recipes);
    let content = content.with_items(items).with_lootboxes(book);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let give = |f: &mut Fixture, path: &str| {
        let stack = [libretrv_world::ItemStack::new(path, 1)];
        let actor = Actor::server();
        f.host
            .grant_items(&mut f.store, actor, "test", alice, &stack, "test")
            .unwrap();
        let held = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == path);
        let (bag, _, slot) = found.unwrap();
        (slot.item.id, bag.index())
    };

    // The heap, on the common tier its dice draw.
    let (item, bag) = give(&mut f, HEAP);
    let mut karma = Karma::new();
    let opened = f.host.registry.open_box(
        SessionId(1),
        item.0 as i64,
        bag,
        lockbox_rule::FREE,
        (&mut karma, false),
        1,
    );
    let reward = opened.unwrap().into_iter().find_map(|out| match out.event {
        WorldEvent::LockboxOpened { reward, .. } => Some(reward),
        _ => None,
    });
    let reward = reward.map(|r| (r.prefab, r.count, r.tier));
    assert_eq!(reward, Some((COMPOST.to_owned(), 1, 0)));

    // The pod, thrown at the ground, bears one Bobble Pod.
    let (item, container) = give(&mut f, POD);
    let now = Instant::now();
    let begin = AbilityInput::Begin {
        item: item.0,
        counter: 1,
        path: POD.to_owned(),
        hit: ShotHit::Full,
    };
    let thrown = AbilityInput::Throw {
        item: item.0,
        counter: 1,
        direction: [1.0, -1.0, 0.0],
        container,
    };
    let registry = &mut f.host.registry;
    let mut events = registry.ability_input(SessionId(1), begin, now);
    events.extend(registry.ability_input(SessionId(1), thrown, now));
    for tick in 1..=25 {
        events.extend(registry.tick(now + TICK * tick));
    }
    let born: Vec<_> = (events.iter())
        .filter_map(|out| match &out.event {
            WorldEvent::MobSpawned(view) => Some((view.kind.clone(), view.position)),
            _ => None,
        })
        .collect();
    let [(kind, [x, y, z])] = &born[..] else {
        panic!("not one pod born: {born:?}");
    };
    assert_eq!(kind, "bobble_pod");
    let at = Position::new(x - 1.0, *y, *z);
    registry
        .move_player(SessionId(1), at, Rotation::default(), [0.0; 3])
        .unwrap();
    let blow = DamageInfo {
        flat: 1_000_000,
        ..DamageInfo::DEFAULT
    };
    let mut cubes = Vec::new();
    for hit in 1..=20 {
        let at = now + Duration::from_secs(2) + Duration::from_millis(500 * hit);
        let struck = registry.strike(SessionId(1), Strike::Ability, Some(&blow), at, &|_| true);
        for out in struck.unwrap().events {
            if let WorldEvent::LootCollected(cube) = out.event {
                assert_eq!(hit, 20, "a cube before the 20th hit");
                cubes.push((cube.owner, cube.prefab, cube.count));
            }
        }
    }
    // At least her vegetable seed, and nothing the pod's rows cannot give, whatever the dice.
    let data = LootboxData::builtin();
    let rolls = &data.pinatas.tags["blastflower_gardening_popper_01"];
    let mut rows: Vec<_> = rolls.anyone.iter().chain(&rolls.thrower).collect();
    let mut given = BTreeSet::new();
    while let Some(row) = rows.pop() {
        given.extend(row.item.clone());
        rows.extend(row.table.iter().flat_map(|table| &data.tables[table].rows));
    }
    let seed = |(owner, prefab, count): &(EntityId, String, u32)| {
        (*owner, prefab.starts_with(SEEDS), *count) == (EntityId(41), true, 1)
    };
    assert!(cubes.iter().any(seed), "{cubes:?}");
    assert!(
        cubes.iter().all(|(_, prefab, _)| given.contains(prefab)),
        "{cubes:?}"
    );

    // The alchemy recipe items: the 16th learnt teaches its own, the 17th the badge's too.
    let mut known = |f: &mut Fixture, tome: &str| {
        let (item, _) = give(f, &format!("item/recipe/{tome}"));
        drain(&mut to_alice);
        f.host
            .consume_item(&mut f.store, SessionId(1), item.0 as i64);
        let own = drain(&mut to_alice);
        let updates = own
            .iter()
            .filter(|m| wire::WorldEntityUpdate::from_raw(m).is_ok());
        let updates = updates.filter_map(|m| update_components(m).pop());
        let lists = updates.filter(|(wire, _)| *wire == 0x1bc);
        let mut lists = lists.filter_map(|(_, body)| known_recipes(&body));
        lists.next_back().unwrap()
    };
    for tome in &tomes[..16] {
        let list = known(&mut f, tome);
        assert_eq!(list.last(), Some(tome), "{list:?}");
    }
    let list = known(&mut f, &tomes[16]);
    let evolving = list.contains(&badge.badge_recipe);
    assert!(evolving && list.contains(&tomes[16]), "{list:?}");
}
