//! Two-headed dragons and conveyances.

use super::*;

/// A made-up launcher of [`wearing_bullet`] at 12 blocks a second under gravity -10, a 0.5 s
/// cooldown, free.
fn zq_launcher(path: &str) -> libretrv_content::tables::AbilityUse {
    use libretrv_content::tables::{AbilityUse, LAUNCHER_USE, Launcher, UseKind, prefab_key};
    AbilityUse {
        path: prefab_key(path),
        components: vec![LAUNCHER_USE],
        kind: UseKind::Launcher(Launcher {
            bullet: prefab_key("abilities/zq/wearing_bullet"),
            cost: 0.0,
            speed: 12.0,
            gravity: -10.0,
            cooldown: 0.5,
            bone: String::new(),
            lift: -0.25,
            repeat: false,
            life: None,
            mask: Vec::new(),
        }),
        ..AbilityUse::default()
    }
}

/// A two-headed dragon puts both its heads on its rider's bar in flight. Each is bound at its own
/// slot type (the install's `dragon_twoheads_*`: the red head at 35, the blue at 29, both of kind
/// 2). It takes both off at its landing.
#[test]
fn two_headed_dragon_fills_bar() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{AbilityUses, IDENTITY_COMPONENT, ItemCatalog, ItemDef};
    use libretrv_content::tables::{MOUNT_DATA_COMPONENT, MountAccessory, Prefabs, prefab_key};
    use libretrv_entity::{Change, ComponentView, Val};
    const RED: &str = "abilities/zq/red_head";
    const BLUE: &str = "abilities/zq/blue_head";
    let (mut f, _, _, _, _) = engine_fixture_with(|path, content| {
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        let uses = [engine_cast(path), zq_launcher(RED), zq_launcher(BLUE)];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        let head = |slot_type, prefab: &str, stands_for| MountAccessory {
            slot_type,
            attach_point: "AP_head".into(),
            prefab: prefab.into(),
            stands_for,
            kind: protocol::WINGS_KIND,
        };
        let dragon = ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            accessories: vec![head(35, RED, 1), head(29, BLUE, 17)],
            ..ItemDef::new(&format!("collections/mount/{SYNTHETIC_MARK}_1"))
        };
        content.items = ItemCatalog::from_items(vec![dragon]).into();
    });
    f.step(1, [40.0, 0.0, 0.0]);
    wear_and_changes(&mut f, 1);
    let riding = |kind| crate::world::actions::Riding {
        slot: Some(12),
        kind,
        shown: Some(12),
        joins: true,
    };
    assert!(f.host.ride(&mut f.store, SessionId(1), riding(0)).is_none());
    let [mine, _] = f
        .host
        .ride(&mut f.store, SessionId(1), riding(protocol::WINGS_KIND))
        .unwrap();
    let components = update_components(&mine);
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let entries = bar.patch(0, 0).unwrap().entries;
    let held: Vec<(u64, String)> = (entries.iter())
        .filter_map(|(slot, change)| match change {
            Change::Update(Val::Obj(held)) => match held.get(0, 0) {
                Some(Val::Prefab { path, .. }) => Some((*slot, path.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let paths: Vec<&str> = held.iter().map(|(_, path)| path.as_str()).collect();
    assert_eq!(paths, [prefab_key(RED), prefab_key(BLUE)]);
    let bound = ComponentView::parse_delta(0x84, &components[1].1).unwrap();
    let mut bound = bound.patch(0, 0).unwrap().entries;
    bound.sort_by_key(|(slot_type, _)| *slot_type);
    let global = |k: usize| Change::Update(Val::Int(400 + i64::try_from(held[k].0).unwrap()));
    assert_eq!(bound, [(29, global(1)), (35, global(0))]);
    // Its landing takes both off and unbinds both.
    let [mine, _] = f.host.ride(&mut f.store, SessionId(1), riding(0)).unwrap();
    let components = update_components(&mine);
    let bound = ComponentView::parse_delta(0x84, &components[1].1).unwrap();
    let unbound = bound.patch(0, 0).unwrap().entries;
    assert!(
        unbound
            .iter()
            .all(|(_, change)| *change == Change::Update(Val::Int(-1)))
    );
    assert_eq!(unbound.len(), 2);
}

/// A conveyance's launcher fires as its rider plays it, on a mount or a boat, and never on foot.
#[test]
fn conveyance_moves_as_ridden() {
    use crate::world::actions::Actions;
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::prefab_key;
    use libretrv_content::tables::{AbilityUses, Applies, ApplyEffects, BARE_EFFECT_COMPONENT};
    use libretrv_content::tables::{BLOCK_TRIGGER_COMPONENT, BlockConverter, BlockEntry, Effect};
    use libretrv_content::tables::{EffectDetail, IDENTITY_COMPONENT, ItemCatalog, ItemDef};
    use libretrv_content::tables::{MOUNT_DATA_COMPONENT, MeleeShape, MountAccessory};
    use libretrv_content::tables::{PlacementMaterial, Prefab, Prefabs, RIDE_TRIGGER_COMPONENT};
    use libretrv_entity::{Change, ComponentView, Obj, Val};
    use libretrv_world::abilities::{AbilityInput, Prediction};
    use libretrv_world::adventure::SEA_LEVEL;
    use libretrv_world::liquids::WATER_VFX;
    use libretrv_world::worlds::ZoneLevel;
    use libretrv_world::{BlockCatalog, BlockKey};
    const CANNON: &str = "abilities/zq/cannon";
    const HULL_CANNON: &str = "collections/boat/zq_cannon";
    let (mut f, mut to_alice, mut to_bob, _, _) = engine_fixture_with(|path, content| {
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        let uses = [
            engine_cast(path),
            zq_launcher(CANNON),
            zq_launcher(HULL_CANNON),
        ];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        // The conveyances she has chosen, each attaching its gun at slot 29 for 17, in any kind.
        let conveyance = |kind: &str, gun: &str| ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            accessories: vec![MountAccessory {
                slot_type: 29,
                attach_point: "AP_head".into(),
                prefab: gun.into(),
                stands_for: 17,
                kind: -1,
            }],
            ..ItemDef::new(&format!("collections/{kind}/{SYNTHETIC_MARK}_1"))
        };
        let items = vec![conveyance("mount", CANNON), conveyance("boat", HULL_CANNON)];
        content.items = ItemCatalog::from_items(items).into();
    });
    // Alice stands beside a colour block she placed; her taps aim at it.
    f.step(1, [40.0, 0.0, 0.0]);
    let (block, t0) = ([105, 85, 64], Instant::now());
    f.host.build(&mut f.store, SessionId(1), place(block), t0);
    wear_and_changes(&mut f, 1);
    let mut tap = |f: &mut Fixture, gun: &str, counter: i64, at: Instant| {
        let (origin, direction) = ([103.5, 86.0, 64.5], [1.0, 0.0, 0.0]);
        push(f, begin(7, counter, gun), at);
        push(
            f,
            AbilityInput::Shot {
                counter,
                origin,
                direction,
            },
            at,
        );
        f.host.drain_inbox(&mut f.store, SessionId(1));
        f.host.think(&mut f.store, at + Duration::from_millis(40));
        drain(&mut to_alice)
    };
    let shell = prefab_key("abilities/zq/wearing_bullet");
    let shells = |messages: &[RawMessage]| -> Vec<wire::WorldSpawnEntity> {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        spawns
            .filter(|spawn| spawn.asset_path.as_deref() == Some(&shell))
            .collect()
    };
    let mut draws = Prediction::new(41);
    let told = tap(&mut f, CANNON, 1, t0);
    draws.next_u64();
    assert!(told.contains(&protocol::cancel_interaction(41, 1)) && shells(&told).is_empty());
    drain(&mut to_bob);
    let riding = |slot, kind| crate::world::actions::Riding {
        slot: Some(slot),
        kind,
        shown: Some(slot),
        joins: true,
    };
    // Its gun works in any kind, so the mount puts it on her bar.
    let mounted = f.host.ride(&mut f.store, SessionId(1), riding(12, 0));
    assert!(mounted.is_some());
    let told = tap(&mut f, CANNON, 2, t0);
    let ready = protocol::cooldown_complete(41, bytes::Bytes::from(prefab_key(CANNON)), "", "");
    let [spawn] = &shells(&told)[..] else {
        panic!("not one shell: {told:?}");
    };
    assert!(!told.contains(&ready));
    let draw = Some(draws.next_u64() as i64);
    assert_eq!((spawn.owner_entity_id, spawn.unknown_7), (Some(41), draw));
    let frames = drain_frames(&mut to_bob);
    let frame = frames.iter().find(|frame| !shells(frame).is_empty());
    let relay = protocol::aim_direction(41, 7, [1.0, 0.0, 0.0]);
    assert_eq!(
        frame.map(|frame| (frame.len(), &frame[0])),
        Some((2, &relay))
    );
    assert!(wear_and_changes(&mut f, 2).1.contains(&block));
    f.host.ride(&mut f.store, SessionId(1), riding(14, 3));
    let told = tap(&mut f, CANNON, 3, t0 + Duration::from_millis(600));
    assert!(told.contains(&protocol::cancel_interaction(41, 3)) && told.contains(&ready));
    let told = tap(&mut f, HULL_CANNON, 4, t0 + Duration::from_millis(600));
    assert_eq!(shells(&told).len(), 1);
    // In flight: a flying mount's launcher joins her bar at take-off under a fresh
    // id and leaves at landing, and a worn 0x5A of kind 2 hears both.
    let (rides, child) = ("abilities/zq/rides", "abilities/zq/rides_child");
    let (mut f, mut to_alice, _, _, _) = engine_fixture_with(|path, content| {
        let effect = |path, components, detail| effect_prefab(path, components, -1.0, detail);
        let applies = Applies {
            effect: prefab_key(child),
            by_holder: true,
            ..Applies::default()
        };
        let detail = EffectDetail::RideTrigger {
            applies,
            slot: -1,
            kind: protocol::WINGS_KIND,
        };
        // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
        let made = [
            effect(rides, vec![RIDE_TRIGGER_COMPONENT], detail),
            effect(child, vec![BARE_EFFECT_COMPONENT, 0x2C], EffectDetail::Bare),
        ];
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs.chain(made));
        let uses = [wearing(path, &[rides]), zq_launcher(CANNON)];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        let mount = ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            accessories: vec![MountAccessory {
                slot_type: 29,
                attach_point: "AP_head".into(),
                prefab: CANNON.into(),
                stands_for: 17,
                kind: protocol::WINGS_KIND,
            }],
            ..ItemDef::new(&format!("collections/mount/{SYNTHETIC_MARK}_1"))
        };
        content.items = ItemCatalog::from_items(vec![mount]).into();
    });
    f.step(1, [40.0, 0.0, 0.0]);
    let t0 = Instant::now();
    let (game, mut actions) = (Game::new(&f, t0), Actions::default());
    // Her client's event, through the game actions to the world host as the game connection
    // carries it; the updates of a change of her bar back.
    let mut act = |f: &mut Fixture, event: &str, params: &[Param]| {
        let context = game.context(tokio::time::Instant::now(), None);
        let riding = actions.on_event(&context, event, params).unwrap().riding;
        f.host.ride(&mut f.store, SessionId(1), riding.unwrap())
    };
    let mounted = [Param::Uint(2), Param::Int(12)];
    assert!(act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted).is_none());
    assert!(map_patches(&drain(&mut to_alice), 41, 0).0.is_empty());
    let before = f.host.own_ids(EntityId(41)).embedded;
    let [mine, theirs] = act(&mut f, net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
    let components = update_components(&mine);
    let wires = |components: &[(u64, Vec<u8>)]| -> Vec<u64> {
        components.iter().map(|(wire, _)| *wire).collect()
    };
    // Her own client is told no kind: it picks its own.
    assert_eq!(wires(&components), [0x194, 0x84]);
    // The others get the conveyance too, gliding without a slot: they keep the mount.
    let gliding = protocol::conveyance_body(protocol::WINGS_KIND, None);
    let told = update_components(&theirs);
    assert_eq!(wires(&told), [0x194, 0x84, protocol::CONVEYANCE_COMPONENT]);
    assert_eq!(told[2].1, gliding);
    let (added, _) = map_patches(&drain(&mut to_alice), 41, 0);
    let [(on, prefab, _)] = &added[..] else {
        panic!("not one effect on: {added:?}");
    };
    assert_eq!(prefab, &prefab_key(child));
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let [(slot, Change::Update(Val::Obj(held)))] = &bar.patch(0, 0).unwrap().entries[..] else {
        panic!("one slot changes: {bar:?}");
    };
    let Some(Val::Prefab { path, id, .. }) = held.get(0, 0) else {
        panic!("the slot holds an item: {held:?}");
    };
    let cannon = u64::try_from(*id).unwrap();
    assert_eq!((path.as_str(), before.contains(&cannon)), (CANNON, false));
    let bound = |body: &[u8]| ComponentView::parse_delta(0x84, body).unwrap().patch(0, 0);
    let global = 400 + i64::try_from(*slot).unwrap();
    let entries = bound(&components[1].1).unwrap().entries;
    assert_eq!(entries, [(29, Change::Update(Val::Int(global)))]);
    // While she flies, the launcher's begin and shot fire.
    push(&f, begin(cannon, 1, CANNON), t0);
    let (origin, direction) = ([103.5, 86.0, 64.5], [1.0, 0.0, 0.0]);
    let shot = AbilityInput::Shot {
        counter: 1,
        origin,
        direction,
    };
    push(&f, shot, t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    f.host.think(&mut f.store, t0 + Duration::from_millis(40));
    let told = drain(&mut to_alice);
    let shell = prefab_key("abilities/zq/wearing_bullet");
    let spawns = told
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
    let fired = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&shell));
    assert!(!told.contains(&protocol::cancel_interaction(41, 1)));
    assert_eq!(fired.count(), 1);
    // Her landing empties the slot and unbinds it, back on the mount.
    let [mine, theirs] = act(&mut f, net_event::DISABLE_WINGS_MOVEMENT, &[]).unwrap();
    assert_eq!(map_patches(&drain(&mut to_alice), 41, 0).1, [*on]);
    let told = update_components(&theirs);
    assert_eq!(told[2].1, protocol::conveyance_body(0, Some(12)));
    let components = update_components(&mine);
    let bar = ComponentView::parse_delta(0x194, &components[0].1).unwrap();
    let empty = Change::Update(protocol::empty_slot());
    assert_eq!(bar.patch(0, 0).unwrap().entries, [(*slot, empty)]);
    let entries = bound(&components[1].1).unwrap().entries;
    assert_eq!(entries, [(29, Change::Update(Val::Int(-1)))]);
    assert_eq!(components.len(), 2);
    // Touchdown's landing in its client's order. A glide's fold before its
    // landing move waits for the ground, so that the block trigger it laid runs.
    let path = |name: &str| prefab_key(&format!("abilities/zq/gl4_{name}"));
    let (mut f, mut to_alice, _, _, _) = engine_fixture_with(|worn, content| {
        let effect =
            |name: &str, components, detail| effect_prefab(&path(name), components, -1.0, detail);
        let rides = EffectDetail::RideTrigger {
            applies: Applies {
                effect: path("s"),
                by_holder: true,
                ..Applies::default()
            },
            slot: protocol::WINGS_SLOT,
            kind: -1,
        };
        let lays = EffectDetail::Apply(ApplyEffects {
            effects: vec![path("b")],
            held: true,
            ends_children: true,
            delay: 2.0,
            ..ApplyEffects::default()
        });
        let feet = vec![BlockEntry {
            effect: path("t"),
            blocks: Vec::new(),
            tracked: false,
        }];
        let lands = EffectDetail::BlockTrigger {
            feet,
            body: Vec::new(),
            with_caster: true,
        };
        let made = [
            effect("r", vec![RIDE_TRIGGER_COMPONENT], rides),
            effect("s", vec![0x5C], lays),
            effect("b", vec![BLOCK_TRIGGER_COMPONENT, 0x2C], lands),
            effect("t", vec![BARE_EFFECT_COMPONENT, 0x2C], EffectDetail::Bare),
        ];
        content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(made));
        let worn = wearing(worn, &[&path("r")]);
        content.abilities = AbilityUses::from_uses([worn]).with_readiness(&content.prefabs);
    });
    let t0 = Instant::now();
    let (game, mut actions) = (Game::new(&f, t0), Actions::default());
    // Her client's events of one frame through the game actions to the world host; what the
    // others are told.
    let mut act = |f: &mut Fixture, frame: &[(&str, Vec<Param>)]| {
        let context = game.context(tokio::time::Instant::now(), None);
        let mut others = Vec::new();
        for (event, params) in frame {
            let answer = actions.on_event(&context, event, params).unwrap();
            if let Some(riding) = answer.riding {
                f.host.ride(&mut f.store, SessionId(1), riding);
            }
            others.extend(answer.others.into_iter().flat_map(|(messages, _)| messages));
        }
        others
    };
    let (mounts, hides) = (
        net_event::SET_CLIENT_MOUNTED,
        net_event::HIDE_EQUIPMENT_SLOT,
    );
    let frame = |state, hide: u64| {
        let mut frame = vec![
            (mounts, vec![Param::Uint(state), Param::Int(13)]),
            (hides, vec![Param::Int(0), Param::Uint(hide), Param::Int(1)]),
        ];
        frame.extend((state != 0).then(|| (net_event::ENABLE_WINGS_MOVEMENT, Vec::new())));
        frame
    };
    let (take_off, fold) = (frame(2, 2), frame(0, 0));
    let riding = |f: &Fixture| f.host.members[&SessionId(1)].riding;
    let think = |f: &mut Fixture, ms| f.host.think(&mut f.store, t0 + Duration::from_millis(ms));
    let prefab = |name: &str, added: &Overrides| added.iter().any(|(_, at, _)| *at == path(name));
    f.step(1, [0.0, 0.0, 0.0]);
    f.step(1, [0.0, 5.0, 0.0]);
    drain(&mut to_alice);
    // The others' updates of one take-off; folded before B, the landing gives no T.
    let others = act(&mut f, &take_off);
    let update = protocol::conveyance_update(41, protocol::WINGS_KIND, Some(13), 1);
    let wings = protocol::wings_movement(41, true);
    assert_eq!(others, [update, protocol::hide_mask_update(41, 1), wings]);
    think(&mut f, 1_700);
    assert_eq!(riding(&f), Some(13));
    act(&mut f, &fold);
    f.step(1, [0.0, 0.0, 0.0]);
    think(&mut f, 2_500);
    let (added, _) = map_patches(&drain(&mut to_alice), 41, 1);
    assert!(!prefab("b", &added) && !prefab("t", &added));
    // Again, past B: the fold 0.15 over the ground ends nothing; the landing tells T, then B goes.
    f.step(1, [0.0, 5.0, 0.0]);
    act(&mut f, &take_off);
    think(&mut f, 2_600);
    let (added, _) = map_patches(&drain(&mut to_alice), 41, 1);
    let (b, ..) = added.iter().find(|(_, at, _)| *at == path("b")).unwrap();
    f.step(1, [0.0, 0.15, 0.0]);
    act(&mut f, &fold);
    let none = (Vec::new(), Vec::new());
    assert_eq!(
        (map_patches(&drain(&mut to_alice), 41, 1), riding(&f)),
        (none, None)
    );
    f.step(1, [0.0, 0.0, 0.0]);
    let told: Vec<_> = (drain(&mut to_alice).iter())
        .map(|m| map_patches(std::slice::from_ref(m), 41, 1))
        .collect();
    let t = told.iter().position(|(added, _)| prefab("t", added));
    let gone = told.iter().position(|(_, gone)| gone.contains(b));
    assert!(t.is_some() && t < gone, "{told:?}");
    // A swimmer's liquid state and water's effect go to her and to Bob, layer by
    // layer, and no gravity.
    // Water's effect under the exe's path, made up but for its component and tag.
    let water = Prefab {
        path: WATER_VFX.into(),
        components: vec![0x136],
        tags: vec!["transient".into()],
        effect: Some(Effect {
            component: 0x136,
            base: effect_base(f32::MIN),
            detail: EffectDetail::Other,
        }),
        ..Prefab::default()
    };
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([water]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let level = ZoneLevel::new(1).unwrap();
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let sea = f
        .host
        .create_tier_world(&mut f.store, admin, level, Some(5));
    f.hub = sea.unwrap().world.id;
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let seat = Seat::Puppet { visible: true };
    let (mut to_alice, _) = f.join_seat(1, alice, 41, seat);
    let (mut to_bob, _) = f.join_seat(2, bob, 42, seat);
    // Above the Sea of Regret past the world's edge, in its top cell, a layer down, back up, out.
    let sea_level = SEA_LEVEL as f32;
    for y in [3.0, 0.4, -0.6, 0.4, 2.0] {
        f.moved(1, [7_000.5, sea_level + y, 40.5]);
    }
    for told in [drain(&mut to_alice), drain(&mut to_bob)] {
        let field = |state: &ComponentView<'_>, num| match state.get(0, num) {
            Some(Val::I64(value) | Val::Int(value)) => Some(value),
            _ => None,
        };
        let states: Vec<[Option<i64>; 3]> = deltas(&told, 41, 0x26)
            .iter()
            .map(|body| {
                let state = ComponentView::parse_delta(0x26, body).unwrap();
                [0, 1, 2].map(|num| field(&state, num))
            })
            .collect();
        let (added, removed) = f1_changes(&told, 41);
        let [(effect, path, ..)] = &added[..] else {
            panic!("water's effect, once: {added:?}");
        };
        assert_eq!(path, WATER_VFX);
        let id = i64::try_from(*effect).unwrap();
        assert_eq!(
            states,
            [
                [Some(id), Some(19), None],
                [None, None, Some(16)],
                [None, None, Some(0)],
                [Some(0), Some(0), None],
            ]
        );
        assert_eq!(removed, [*effect]);
        let transforms = deltas(&told, 41, 0x2E);
        let gravity = |body: &[u8]| ComponentView::parse_delta(0x2E, body).unwrap().get(0, 3);
        assert!(transforms.iter().all(|body| gravity(body).is_none()));
    }
    // A galleon tramples nothing and its 18 particle mappings ride with it, a costume's before
    // them; a dragon's destroyer breaks the dirt its box overlaps.
    const HARVESTER: &str = "abilities/zq/harvester";
    const DESTROYER: &str = "abilities/zq/destroyer";
    const TUFT: &str = "placeable/block/natural/zq_tuft";
    const DIRT: &str = "placeable/block/natural/zq_dirt";
    const HARD: &str = "placeable/block/natural/zq_hard_dirt";
    let (mut f, mut to_alice, _, _, _) = engine_fixture_with(|path, content| {
        // A grass tuft (block type 8), dirt (1) and hard dirt (50) in the palette; a harvester and
        // a destroyer: block converters.
        let key = |path, block_type| {
            let material = PlacementMaterial {
                block_type,
                flags: 0,
                value: 0,
            };
            BlockKey::with_material(path, material)
        };
        // Its hits' power is the data's, here made up.
        let tuning = include_str!("../../../../../../data/tuning.yaml")
            .replace("trample_power: 1000", "trample_power: 777");
        let mobs = include_str!("../../../../../../data/mobs.yaml");
        let biomes = include_str!("../../../../../../data/biomes.yaml");
        let traps = include_str!("../../../../../../data/traps.yaml");
        content.data = Arc::new(Data::parse(mobs, biomes, &tuning, traps).unwrap());
        let keys = content.blocks.iter().map(|entry| entry.key.clone());
        let keys = keys.chain([key(TUFT, 8), key(DIRT, 1), key(HARD, 50)]);
        content.blocks = BlockCatalog::from_keys(keys).unwrap();
        let converter = |path, hardness, y| Prefab {
            path: prefab_key(path),
            converter: Some(Box::new(BlockConverter {
                hardness,
                refused_flags: 2,
                shape: MeleeShape::Box { size: [1.0; 3] },
                offset: [0.0, y, 0.0],
                period: 1.0 / 60.0,
                refused: Vec::new(),
                allowed: Vec::new(),
            })),
            ..Prefab::default()
        };
        let harvester = converter(HARVESTER, [100, 100], 0.5);
        let destroyer = converter(DESTROYER, [0, 200], -0.5);
        let prefabs = content.prefabs.iter().cloned();
        let added = [wearing_bullet(), harvester, destroyer];
        content.prefabs = Prefabs::from_prefabs(prefabs.chain(added));
        let uses = [
            engine_cast(path),
            zq_launcher(CANNON),
            zq_launcher(HULL_CANNON),
        ];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        // Her dragon, its cannon in flight; her galleon, its cannon in any kind; her clipper.
        let cannon = |prefab: &str, kind| MountAccessory {
            slot_type: 29,
            attach_point: "AP_cannon".into(),
            prefab: prefab.into(),
            stands_for: 17,
            kind,
        };
        let item = |kind: &str, n: u32, tags: &[&str]| ItemDef {
            components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
            tags: tags.iter().map(|&tag| tag.into()).collect(),
            ..ItemDef::new(&format!("collections/{kind}/{SYNTHETIC_MARK}_{n}"))
        };
        let dragon = ItemDef {
            riding_abilities: vec![HARVESTER.into(), DESTROYER.into()],
            accessories: vec![cannon(CANNON, 2)],
            ..item("mount", 1, &[])
        };
        let galleon = ItemDef {
            accessories: vec![cannon(HULL_CANNON, -1)],
            ..item("boat", 1, &["galleon"])
        };
        let items = vec![dragon, galleon, item("boat", 2, &["clipper"])];
        content.items = ItemCatalog::from_items(items).into();
    });
    let content = Arc::clone(f.host.registry.content());
    let (game, mut actions) = (Game::new(&f, Instant::now()), Actions::default());
    // Her client's event, through the game actions to the world host: the hide mask, then the
    // ride, whose updates come back.
    let mut act = |f: &mut Fixture, event: &str, params: &[Param]| {
        let context = game.context(tokio::time::Instant::now(), None);
        let answer = actions.on_event(&context, event, params).unwrap();
        if let Some(mask) = answer.weapon_hidden {
            f.host.hide_weapon(SessionId(1), mask);
        }
        f.host.ride(&mut f.store, SessionId(1), answer.riding?)
    };
    let mounted = |state: u64, slot: i64| [Param::Uint(state), Param::Int(slot)];
    let component = |update: &RawMessage, wire: u64| {
        let mut components = update_components(update).into_iter();
        components.find(|(found, _)| *found == wire).unwrap().1
    };
    // An update's 0x1CA particle mappings, whole and keyed from 0, or a delta of them; a 0x194 or
    // 0x84 delta's field 0.
    let mappings = |update: &RawMessage| -> Vec<Val> {
        let body = component(update, 0x1CA);
        let view = ComponentView::parse(0x1CA, &body).unwrap();
        let Some(Val::Map(particles)) = view.get(0, 2) else {
            panic!("no particles");
        };
        let keys = particles.iter().map(|(key, _)| *key);
        assert!(keys.eq(0..particles.len() as u64));
        particles.into_iter().map(|(_, mapping)| mapping).collect()
    };
    let changed = |update: &RawMessage| {
        let delta = component(update, 0x1CA);
        let view = ComponentView::parse_delta(0x1CA, &delta).unwrap();
        view.patch(0, 2).unwrap()
    };
    let mapping = |name: String, file: String| {
        Val::Obj(Obj::new().with(0, Val::Str(name)).with(1, Val::Str(file)))
    };
    let entries = |update: &RawMessage, wire| {
        let delta = component(update, wire);
        let view = ComponentView::parse_delta(wire, &delta).unwrap();
        view.patch(0, 0).unwrap().entries
    };
    // A tuft beside her, past the plaza.
    f.step(1, [40.0, 0.0, 0.0]);
    let tuft = [0, 1, 2].map(|axis| (f.spawn[axis] + [41.0, 0.0, 0.0][axis]).floor() as i32);
    let id = content.blocks.ids_of_path(TUFT)[0];
    let at = BlockPos::new(tuft[0], tuft[1], tuft[2]);
    f.host
        .edit_block(SessionId(1), at, Block::Palette(id))
        .unwrap();
    wear_and_changes(&mut f, 1);
    // Her galleon passes it, its 18 mappings added after hers, for her and for Bob.
    let [mine, theirs] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 14)).unwrap();
    f.step(1, [41.0, 0.0, 0.0]);
    assert!(!wear_and_changes(&mut f, 1).1.contains(&tuft), "trampled");
    let added = changed(&mine);
    assert_eq!(changed(&theirs), added);
    // A costume while she sails: the boat's after the costume's, those the mount added.
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let (_, stem) = CLASS_NUMBERS
        .iter()
        .find(|(number, _)| *number == class)
        .unwrap();
    let costume = format!("{SYNTHETIC_MARK}_{stem}_costume");
    drain(&mut to_alice);
    f.host
        .costume(&mut f.store, SessionId(1), &costume, true)
        .unwrap();
    let costumed = mappings(&drain(&mut to_alice)[0]);
    let (own, sailed) = costumed.split_at(costumed.len() - 18);
    let name = format!("$VFX_{SYNTHETIC_MARK}_COSTUME");
    let worn = mapping(name, format!("{costume}.pkfx"));
    assert_eq!(own.last(), Some(&worn));
    let boat = (added.count - 18..).zip(sailed.iter().cloned().map(Change::Replace));
    assert!(added.entries.into_iter().eq(boat) && added.removed.is_empty());
    let wake = "Particles/character_boat_waterWake_01.pkfx";
    assert!(sailed.contains(&mapping("$VFX_BOAT_WAKE_WATER".into(), wake.into())));
    // Off, exactly the boat's go.
    let [mine, _] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0, 14)).unwrap();
    let (removed, own) = (changed(&mine), own.len() as u64);
    assert!(removed.entries.is_empty() && removed.removed.into_iter().eq(own..own + 18));
    assert_eq!(removed.count, own);
    // Her dragon tramples the tuft; in flight its cannon takes slot 29, and in one frame she
    // swaps to the galleon, whose cannon takes it.
    let under = |x: f32| [f.spawn[0] + x, f.spawn[1] - 1.0, f.spawn[2]].map(|v| v.floor() as i32);
    let (dirt, hard) = (under(41.0), under(43.0));
    for (cell, path) in [(dirt, DIRT), (hard, HARD)] {
        let id = Block::Palette(content.blocks.ids_of_path(path)[0]);
        let at = BlockPos::new(cell[0], cell[1], cell[2]);
        f.host.edit_block(SessionId(1), at, id).unwrap();
    }
    wear_and_changes(&mut f, 1);
    assert!(act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 12)).is_none());
    f.step(1, [41.0, 0.0, 0.0]);
    let (damage, changes) = wear_and_changes(&mut f, 1);
    assert!(changes.contains(&tuft) && changes.contains(&dirt));
    let hit = |cell, amount| (cell, amount, Some(777), Some(41));
    assert!(damage.contains(&hit(tuft, 1)) && damage.contains(&hit(dirt, 150)));
    f.step(1, [43.0, 0.0, 0.0]);
    let (damage, changes) = wear_and_changes(&mut f, 1);
    assert!(!changes.contains(&hard) && damage.iter().all(|hit| hit.0 != hard));
    let [mine, _] = act(&mut f, net_event::ENABLE_WINGS_MOVEMENT, &[]).unwrap();
    let flying = (entries(&mine, 0x194), entries(&mine, 0x84));
    act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0, 12));
    let [mine, _] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 14)).unwrap();
    let sailing = (entries(&mine, 0x194), entries(&mine, 0x84));
    let holds = |entries: &[(u64, Change)]| match entries {
        [(slot, Change::Update(Val::Obj(held)))] => match held.get(0, 0) {
            Some(Val::Prefab { path, .. }) => Some((*slot, path.clone())),
            _ => None,
        },
        _ => None,
    };
    let (slot, path) = holds(&flying.0).unwrap();
    let hull = Some((slot, HULL_CANNON.to_owned()));
    assert_eq!((path.as_str(), holds(&sailing.0)), (CANNON, hull));
    let bound = Change::Update(Val::Int(400 + i64::try_from(slot).unwrap()));
    assert_eq!(
        (&flying.1, sailing.1),
        (&vec![(29, bound)], flying.1.clone())
    );
    // Her clipper adds 12.
    act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0, 14));
    let clipper = format!("collections/boat/{SYNTHETIC_MARK}_2");
    f.host
        .equip(&mut f.store, SessionId(1), 9, &clipper)
        .unwrap();
    let [mine, _] = act(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2, 14)).unwrap();
    let added = changed(&mine);
    assert_eq!((added.entries.len(), added.count), (12, own + 12));
}
