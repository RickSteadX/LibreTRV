//! How walkers, minions, creatures, chests and turrets go out.

use super::*;

/// A walker's birth, activation and states go out on its brain's component.
#[test]
fn walker_states_go_on_brain() {
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::MobState;
    use libretrv_world::ability_entities::MinionView;
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Its one frame's update, as (wire, fields).
    let run = |event: WorldEvent| {
        let frames = f
            .host
            .encode(&event, SessionId(1), &Default::default(), None);
        assert_eq!(frames.len(), 1);
        let bytes = frames[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
        (forms(bytes), bytes.to_vec())
    };
    let wires = |event| -> Vec<u64> { run(event).0.iter().map(|form| form.0).collect() };
    // Made-up values: Alice's walker 900.
    let minion = EntityId(900);
    let born = |brain: &str, start| {
        WorldEvent::MinionSpawned(Box::new(MinionView {
            entity: minion,
            prefab: "abilities/test/walker".into(),
            skeleton: None,
            armed: false,
            position: [1.5, 33.5, 2.25],
            velocity: [1.0, 4.0, 2.0],
            yaw: Some(0.5),
            owner: EntityId(41),
            team: 1,
            parent: None,
            home: [1, 32, 2],
            brain: brain.into(),
            items: Vec::new(),
            slots: 16,
            stats: None,
            start,
            health: Some(100.0),
            tags: Vec::new(),
        }))
    };
    let (chicken, _) = run(born("meleeBasic", Some(Instant::now())));
    assert_eq!(chicken[0], (0x2E, vec![(0, 0), (0, 1), (0, 6)]));
    let order: Vec<u64> = chicken.iter().map(|form| form.0).collect();
    assert_eq!(
        order,
        [0x2E, 0x56, 0x0C, 0x0E, 0x02, 0x50, 0xDE, 0x162, 0x76]
    );
    // A creature's slots hold its abilities, from slot 0, in their order.
    let WorldEvent::MinionSpawned(mut view) = born("meleeBasic", None) else {
        unreachable!()
    };
    view.items = vec![
        (EntityId(901), "abilities/test/cut".into()),
        (EntityId(902), "abilities/test/stomp".into()),
    ];
    let (creature, bytes) = run(WorldEvent::MinionSpawned(view));
    assert_eq!(creature[1].0, 0x16);
    let at = |text: &str| bytes.windows(text.len()).position(|w| w == text.as_bytes());
    assert!(at("abilities/test/cut") < at("abilities/test/stomp"));
    assert!(at("abilities/test/cut").is_some());
    // A phoenix's: 0xDE f1 names 0x25C by its registry index, and its states go on it.
    let (phoenix, bytes) = run(born("minionMelee", None));
    let order: Vec<u64> = phoenix.iter().map(|form| form.0).collect();
    assert_eq!(order, [0x2E, 0x56, 0x0C, 0x0E, 0x02, 0x50, 0xDE, 0x25C]);
    // Its spawner's tags follow 0x0C.
    let WorldEvent::MinionSpawned(mut lootless) = born("minionMelee", None) else {
        unreachable!()
    };
    lootless.tags = vec!["noloot".into()];
    let (tagged, written) = run(WorldEvent::MinionSpawned(lootless));
    assert_eq!((tagged[3].0, &tagged[3].1[..]), (0xD4, &[(0, 1)][..]));
    assert!(written.windows(6).any(|w| w == b"noloot"));
    let host = UpdateView::parse(&bytes).unwrap();
    assert_eq!(host.component(0xDE).unwrap().get(0, 1), Some(Val::Int(302)));
    let activated = |brain: &str| WorldEvent::WalkerActivated {
        minion,
        brain: brain.into(),
    };
    assert_eq!(wires(activated("meleeBasic")), [0x58, 0x26, 0x0E, 0x76]);
    assert_eq!(wires(activated("minionMelee")), [0x58, 0x26, 0x0E, 0x25C]);
    let state = |brain: &str, state| WorldEvent::WalkerState {
        minion,
        brain: brain.into(),
        state,
    };
    let chase = MobState::Chase {
        target: EntityId(950),
    };
    assert_eq!(wires(state("meleeBasic", chase)), [0x56, 0x0E, 0x76]);
    assert_eq!(wires(state("minionMelee", chase)), [0x56, 0x0E, 0x25C]);
    assert_eq!(wires(state("meleeBasic", MobState::Idle)), [0x76]);
    // A phoenix that lost its target idles with no target told.
    assert_eq!(wires(state("minionMelee", MobState::Idle)), [0x56, 0x25C]);
    // One that goes to its owner changes its state alone.
    assert_eq!(wires(state("minionMelee", MobState::Follow)), [0x25C]);
}

#[test]
fn minion_birth_activation_and_growth_forms() {
    use libretrv_world::ability_entities::{InheritedStats, MinionView};
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    // Made-up values: Alice's turret 900 with its slot's ability 902, two stats of hers.
    let birth = WorldEvent::MinionSpawned(Box::new(MinionView {
        entity: EntityId(900),
        prefab: "abilities/test/plant".into(),
        skeleton: None,
        armed: false,
        position: [1.5, 32.001, 2.25],
        velocity: [0.0; 3],
        yaw: Some(0.5),
        owner: EntityId(41),
        team: 1,
        parent: None,
        home: [1, 32, 2],
        brain: "turret".into(),
        items: vec![(EntityId(902), "abilities/test/plant_shoot".into())],
        slots: 16,
        stats: Some(InheritedStats {
            values: Box::new([3.0; libretrv_world::stats::STAT_COUNT]),
            listed: vec![1, 25],
            whole: false,
        }),
        start: Some(Instant::now()),
        health: None,
        tags: Vec::new(),
    }));
    let encode = |event: &WorldEvent| {
        let mut frames = f
            .host
            .encode(event, SessionId(1), &Default::default(), None);
        assert_eq!(frames.len(), 1);
        let (mut frame, via) = frames.remove(0);
        assert_eq!((frame.len(), via), (1, Via::World(Delivery::Reliable)));
        frame.remove(0)
    };
    // A form-A spawn without fields 6 and 7, its overrides those of the official plants, in their
    // order: 0x2E, the gatling's 0x16, 0x56, 0x0C, 0x0E, 0x50, 0xDE, 0x162 and 0x76.
    let spawn = encode(&birth);
    assert_eq!(spawn.type_id, wire::WorldSpawnEntity::TYPE_ID);
    assert!(spawn.field(6).is_none() && spawn.field(7).is_none());
    let run = spawn.field(1).unwrap().value.as_bytes().unwrap();
    let expected: [(u64, &[(usize, u64)]); 9] = [
        (0x2E, &[(0, 0), (0, 6)]),
        (0x16, &[(0, 0)]),
        (0x56, &[(0, 10), (0, 15), (0, 26)]),
        (0x0C, &[(0, 0), (0, 1)]),
        (0x0E, &[(0, 0)]),
        (0x50, &[(0, 3)]),
        (0xDE, &[(0, 1)]),
        (0x162, &[(0, 5)]),
        (0x76, &[(1, 0)]),
    ];
    let expected: Vec<(u64, Vec<(usize, u64)>)> = expected
        .iter()
        .map(|(wire, fields)| (*wire, fields.to_vec()))
        .collect();
    assert_eq!(forms(run), expected);
    // Its activation: the mobs' without 0x0E.
    let activation = encode(&WorldEvent::MinionActivated {
        minion: EntityId(900),
    });
    let run = activation.field(1).unwrap().value.as_bytes().unwrap();
    let wires: Vec<u64> = forms(run).into_iter().map(|(wire, _)| wire).collect();
    assert_eq!(wires, [0x58, 0x26, 0x76]);
    // A growth: its scale, its capsule's radius and height, its box, in one update.
    let scaled = encode(&WorldEvent::Scaled {
        entity: EntityId(900),
        scale: 0.45,
        capsule: Some([3.0, 6.0]),
        bounds: Some([1.5; 3]),
    });
    let run = scaled.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(
        forms(run),
        [
            (0x2E, vec![(0, 4)]),
            (0x0A, vec![(0, 4)]),
            (0x2A, vec![(0, 0)])
        ]
    );
    // A berserker's add frames: a first stack's 0x0A with its f4's f2
    // alone, a later stack's 0x2A alone.
    let reshaped = |height, bounds| {
        encode(&WorldEvent::Reshaped {
            entity: EntityId(900),
            scale: None,
            radius: None,
            height,
            bounds,
        })
    };
    let first = reshaped(Some(3.2), None);
    let run = first.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(forms(run), [(0x0A, vec![(0, 4)])]);
    let update = libretrv_entity::UpdateView::parse(run).unwrap();
    let shape = update.component(0x0A).and_then(|body| body.get(0, 4));
    let Some(libretrv_entity::Val::Obj(shape)) = shape else {
        panic!("{shape:?}");
    };
    assert_eq!(shape.fields(0), [(2, libretrv_entity::Val::F32(3.2))]);
    let later = reshaped(None, Some([0.55, 1.65, 0.55]));
    let run = later.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(forms(run), [(0x2A, vec![(0, 0)])]);
}

/// A creature's birth names its spawner in 0x0C f2, and f1 only off its prefab's team
/// (the five captures and hub-world).
#[test]
fn creature_birth_names_spawner() {
    use crate::world::content::{BIRTH_COMPONENTS, CREATURE_KIND, MobCatalog, plain_view};
    use libretrv_content::tables::{Prefab, Prefabs, prefab_key};
    use libretrv_entity::{UpdateView, Val, wires};
    use libretrv_world::ability_entities::MinionView;
    let (plant, decoy) = ("abilities/test/zq_plant", "abilities/test/zq_decoy");
    let mut content = (*tables::placeholder()).clone();
    let of_team = |path: &str, team| Prefab {
        path: prefab_key(path),
        team: Some(team),
        ..Prefab::default()
    };
    let held = [of_team(plant, 0), of_team(decoy, 1)];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(held));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    // Its 0x0C's fields with their values, as anyone is told it.
    let team = |f: &Fixture, event: &WorldEvent| -> Vec<(u64, Val)> {
        let frames = f
            .host
            .encode(event, SessionId(1), &Default::default(), None);
        let run = frames[0].0[0].field(1).unwrap().value.as_bytes().unwrap();
        let update = UpdateView::parse(run).unwrap();
        let team = update.component(wires::TEAM).unwrap();
        let fields = team.fields(0).into_iter();
        fields.map(|num| (num, team.field(num).unwrap())).collect()
    };
    let (owner, spawner) = (Val::I64(41), Val::I64(950));
    let minion = |prefab: &str, parent| {
        WorldEvent::MinionSpawned(Box::new(MinionView {
            entity: EntityId(900),
            prefab: prefab.into(),
            skeleton: None,
            armed: false,
            position: [1.5, 32.001, 2.25],
            velocity: [0.0; 3],
            yaw: None,
            owner: EntityId(41),
            team: 1,
            parent,
            home: [1, 32, 2],
            brain: "immobile".into(),
            items: Vec::new(),
            slots: 0,
            stats: None,
            start: None,
            health: None,
            tags: Vec::new(),
        }))
    };
    // A 0x11A's spawn of a prefab of team 0, a client seed's, and a decoy's of its prefab's team.
    let spawned = team(&f, &minion(plant, Some(EntityId(950))));
    assert_eq!(
        spawned,
        [(0, owner.clone()), (1, Val::I64(1)), (2, spawner.clone())]
    );
    let seeded = team(&f, &minion(plant, None));
    assert_eq!(seeded, [(0, owner.clone()), (1, Val::I64(1))]);
    let own_team = team(&f, &minion(decoy, Some(EntityId(41))));
    assert_eq!(own_team, [(0, owner.clone()), (2, owner)]);
    // A zone spawn of a prefab of the mobs' team, then of one of the players' team.
    let (data, tortoise) = (Data::builtin(), mob("tortoise"));
    let mut view = plain_view(data, tortoise, 70_002, [3.5, 32.0, 3.5], [3, 32, 3], 0.0);
    (view.entity, view.owner) = (EntityId(70_001), Some(EntityId(950)));
    let zone = WorldEvent::MobSpawned(Box::new(view));
    let ours = [(0, spawner.clone()), (2, spawner.clone())];
    assert_eq!(team(&f, &zone), ours);
    let friendly = Prefab {
        path: prefab_key(&data.mob(tortoise).prefab),
        kind: CREATURE_KIND,
        components: BIRTH_COMPONENTS.into(),
        slots: Some(16),
        stats: Some(vec![0.0; 47]),
        team: Some(1),
        ..Prefab::default()
    };
    let catalog = MobCatalog::of(&Prefabs::from_prefabs([friendly]), data);
    f.host.set_mobs(Arc::new(catalog));
    let mobs = Val::I64(protocol::MOB_TEAM);
    assert_eq!(
        team(&f, &zone),
        [(0, spawner.clone()), (1, mobs), (2, spawner)]
    );
}

#[test]
fn minion_wears_owner_skin_parts() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, Patch, UpdateView, Val};
    use libretrv_world::ability_entities::MinionView;
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Made-up values: Alice's plant 900 on the flower skeleton the level skin of her class (the
    // adventurer) dresses, as the gatling's prefab hangs no parts of its own on its skeleton.
    let born = |skeleton: &str| {
        WorldEvent::MinionSpawned(Box::new(MinionView {
            entity: EntityId(900),
            prefab: "abilities/test/plant".into(),
            skeleton: Some(skeleton.to_owned()),
            armed: false,
            position: [1.5, 32.001, 2.25],
            velocity: [0.0; 3],
            yaw: None,
            owner: EntityId(41),
            team: 1,
            parent: None,
            home: [1, 32, 2],
            brain: "immobile".into(),
            items: Vec::new(),
            slots: 0,
            stats: None,
            start: Some(Instant::now()),
            health: None,
            tags: Vec::new(),
        }))
    };
    let run = |event: &WorldEvent, to| {
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), None);
        let [(frame, _)] = &frames[..] else {
            panic!("{frames:?}");
        };
        frame[0]
            .field(1)
            .unwrap()
            .value
            .as_bytes()
            .unwrap()
            .to_vec()
    };
    let part = |piece: &str, point: &str| {
        let blueprint = format!("C_P_{SYNTHETIC_MARK}_adventurer_{piece}");
        Val::Obj(
            libretrv_entity::Obj::new()
                .with(0, Val::Str(blueprint))
                .with(1, Val::Str(point.into())),
        )
    };
    let parts = [part("flower_bot", "AP_bot"), part("flower_top", "AP_top")];
    let flower = born(&format!("{SYNTHETIC_MARK}_adventurer_flower.skeleton.gr2"));
    // Its owner and the others see its parts: entries 0 and 1 of the rig's map, and the same
    // parts in 0x178 f1.
    for to in [1, 2] {
        let bytes = run(&flower, to);
        let update = UpdateView::parse(&bytes).unwrap();
        let rig = update.component(0x50).unwrap();
        let Some(Patch { count, entries, .. }) = rig.patch(0, 1) else {
            panic!("no parts in the rig");
        };
        assert_eq!(count, 2);
        let inserted: Vec<(u64, Val)> = entries
            .into_iter()
            .map(|(key, change)| match change {
                Change::Replace(value) => (key, value),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(inserted, [(0, parts[0].clone()), (1, parts[1].clone())]);
        assert_eq!(
            update.component(0x178).unwrap().get(0, 1),
            Some(Val::List(parts.to_vec()))
        );
    }
    // A skeleton the skin does not dress keeps its prefab's parts: nothing of them is sent.
    let bytes = run(&born("zq_bulb.skeleton.gr2"), 1);
    let update = UpdateView::parse(&bytes).unwrap();
    assert_eq!(update.component(0x50).unwrap().fields(0), [3]);
    assert!(update.component(0x178).is_none());
}

#[test]
fn armed_minion_carries_owner_weapon() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, Patch, UpdateView, Val};
    use libretrv_world::ability_entities::MinionView;
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Made-up values: Alice's staff 900 of a bare skeleton no skin dresses, as the Fae
    // Trickster's (0x16E f8 set); her class's first weapon entry is its melee one at `AP_r_prop`.
    let unarmed = MinionView {
        entity: EntityId(900),
        prefab: "abilities/test/staff".into(),
        skeleton: Some("zq_staff.skeleton.gr2".into()),
        armed: false,
        position: [1.5, 32.001, 2.25],
        velocity: [0.0; 3],
        yaw: None,
        owner: EntityId(41),
        team: 1,
        parent: None,
        home: [1, 32, 2],
        brain: "turret".into(),
        items: Vec::new(),
        slots: 0,
        stats: None,
        start: None,
        health: None,
        tags: Vec::new(),
    };
    let armed = MinionView {
        armed: true,
        ..unarmed.clone()
    };
    let run = |view: &MinionView, to| {
        let event = WorldEvent::MinionSpawned(Box::new(view.clone()));
        let frames = f
            .host
            .encode(&event, SessionId(to), &Default::default(), None);
        let [(frame, _)] = &frames[..] else {
            panic!("{frames:?}");
        };
        frame[0]
            .field(1)
            .unwrap()
            .value
            .as_bytes()
            .unwrap()
            .to_vec()
    };
    let weapon = Val::Obj(
        libretrv_entity::Obj::new()
            .with(
                0,
                Val::Str(format!("{SYNTHETIC_MARK}_adventurer_weapon.blueprint")),
            )
            .with(1, Val::Str("AP_weapon".into())),
    );
    // Its owner and the others see one part, her starter weapon's model at `AP_weapon`, in the
    // rig alone.
    for to in [1, 2] {
        let bytes = run(&armed, to);
        let update = UpdateView::parse(&bytes).unwrap();
        let rig = update.component(0x50).unwrap();
        let Some(Patch { count, entries, .. }) = rig.patch(0, 1) else {
            panic!("no parts in the rig");
        };
        assert_eq!(count, 1);
        assert!(matches!(&entries[..], [(0, Change::Replace(part))] if *part == weapon));
        assert!(update.component(0x178).is_none());
    }
    // Unarmed, it keeps its prefab's bare rig: its scale alone.
    let bytes = run(&unarmed, 1);
    let update = UpdateView::parse(&bytes).unwrap();
    assert_eq!(update.component(0x50).unwrap().fields(0), [3]);
    assert!(update.component(0x178).is_none());
}

#[test]
fn chest_breaks_toward_attacker() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let encode = |event: &WorldEvent, to| {
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), None);
        let [(frame, _)] = &frames[..] else {
            panic!("{frames:?}");
        };
        frame.clone()
    };
    let params = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).unwrap();
        net_event::parse_params(&event.params.bytes).unwrap()
    };
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    // Alice's critical swing takes the chest 700 to 2 (the official frame, seen).
    let mut hit = WorldEvent::PropHit {
        entity: EntityId(700),
        attacker: EntityId(41),
        kind: libretrv_world::HitKind::Swing,
        health_after: 2,
        critical: true,
        text: 1,
        yaw: 0.5,
    };
    let own = encode(&hit, 1);
    assert_eq!(
        names(&own),
        [
            "SetHealthLocal",
            "DamageReceived",
            "QueueCombatText",
            "OnDamageDealt",
            update.as_str()
        ]
    );
    let number = [41, 700, 1].map(Param::Int64);
    assert_eq!(params(&own[2]), [&number[..], &[Param::Int(3)]].concat());
    assert_eq!(
        names(&encode(&hit, 2)),
        ["SetHealthLocal", "DamageReceived", update.as_str()]
    );
    // Her breaking hit flies it off towards her.
    if let WorldEvent::PropHit { health_after, .. } = &mut hit {
        *health_after = 0;
    }
    let broke = encode(&hit, 1);
    let shown = [
        "SetHealthLocal",
        "DamageReceived",
        "PlayDyingEffects",
        "QueueCombatText",
    ];
    assert_eq!(names(&broke), [&shown[..], &["OnDamageDealt"]].concat());
    assert_eq!(
        params(&broke[2])[1],
        Param::Vec3f([0.5f32.sin(), 0.0, 0.5f32.cos()])
    );
}

#[test]
fn turret_turn_and_use_forms() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let encode = |event: &WorldEvent, to| {
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), None);
        let [(frame, via)] = &frames[..] else {
            panic!("{frames:?}");
        };
        assert_eq!(*via, Via::World(Delivery::Reliable));
        frame.clone()
    };
    let run = |message: &RawMessage| forms(message.field(1).unwrap().value.as_bytes().unwrap());
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    // Made-up values: Alice's turret 900 takes the mob 950, turns to it and uses its slot 0.
    let (turret, mob) = (EntityId(900), EntityId(950));
    let target = encode(
        &WorldEvent::MinionTargeted {
            minion: turret,
            target: Some(mob),
        },
        1,
    );
    assert_eq!(
        run(&target[0]),
        [(0x56, vec![(0, 8), (0, 18)]), (0x76, vec![(0, 0)])]
    );
    let turn = encode(
        &WorldEvent::MinionTurned {
            minion: turret,
            yaw: 0.5,
        },
        1,
    );
    assert_eq!(names(&turn), ["SetRotationLocal", update.as_str()]);
    assert_eq!(run(&turn[1]), [(0x2E, vec![(0, 6)])]);
    let used = encode(
        &WorldEvent::MinionUsed {
            minion: turret,
            slot: 0,
        },
        1,
    );
    assert_eq!(names(&used), ["UseItemInSlot"]);
    let cooled = encode(
        &WorldEvent::MinionCooled {
            minion: turret,
            path: "abilities/zq/strike".into(),
        },
        1,
    );
    let complete = bytes::Bytes::from_static(b"abilities/zq/strike");
    assert_eq!(
        cooled,
        [protocol::cooldown_complete(turret.0, complete, "", "")]
    );
    // Its bullet's hit: Alice's client gets its number of kind 4 and `OnDamageDealt` on it; Bob's
    // neither.
    let hit = WorldEvent::MobHit {
        mob,
        attacker: turret,
        kind: libretrv_world::HitKind::Shot,
        health_after: 700.0,
        died: false,
        provoked: false,
        amount: 300.4,
        critical: false,
        text: 4,
        yaw: 0.0,
        stopped: None,
        form: libretrv_world::HitForm::Direct,
        owner: Some(EntityId(41)),
        creature: true,
    };
    let (own, seen) = (encode(&hit, 1), encode(&hit, 2));
    let shown = [
        "SetHealthLocal",
        "DamageReceived",
        "QueueCombatText",
        "OnDamageDealt",
        update.as_str(),
    ];
    assert_eq!(names(&own), shown);
    let text = wire::WorldNetEvent::from_raw(&own[2]).unwrap();
    assert_eq!(
        net_event::parse_params(&text.params.bytes).unwrap(),
        [
            Param::Int64(900),
            Param::Int64(950),
            Param::Int64(300),
            Param::Int(4)
        ]
    );
    assert_eq!(
        names(&seen),
        ["SetHealthLocal", "DamageReceived", update.as_str()]
    );
    // A fuse's death has no creature's state to clear.
    let mut fuse = hit.clone();
    if let WorldEvent::MobHit { died, creature, .. } = &mut fuse {
        (*died, *creature) = (true, false);
    }
    assert_eq!(
        names(&encode(&fuse, 2)),
        ["SetHealthLocal", "DamageReceived", "PlayDyingEffects"]
    );
    // A hit of her minion's effect names Alice herself: its f22 all the same, 3 when critical.
    let kind = |critical| {
        let mut through = hit.clone();
        if let WorldEvent::MobHit {
            attacker,
            critical: crit,
            ..
        } = &mut through
        {
            (*attacker, *crit) = (EntityId(41), critical);
        }
        let own = encode(&through, 1);
        let text = wire::WorldNetEvent::from_raw(&own[2]).unwrap();
        net_event::parse_params(&text.params.bytes)
            .unwrap()
            .into_iter()
            .nth(3)
    };
    assert_eq!(
        (kind(false), kind(true)),
        (Some(Param::Int(4)), Some(Param::Int(3)))
    );
}
