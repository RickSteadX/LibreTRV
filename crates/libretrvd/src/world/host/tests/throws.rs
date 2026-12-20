//! Thrown bombs and creatures, and the grapple.

use super::*;

/// A bomb thrown from the bag draws once, takes one, and its blast breaks a block.
#[test]
fn thrown_bomb_breaks_block() {
    use crate::world::actions::Actions;
    use libretrv_content::tables::{AbilityUse, AbilityUses, Explosion, ItemCatalog, ItemDef};
    use libretrv_content::tables::{MeleeShape, Prefab, Prefabs, Spawner, prefab_key};
    const BOMB: &str = "item/zq/bomb";
    const BLAST: &str = "abilities/zq/blast";
    const GLITTER: &str = "abilities/zq/glitter";
    let (mut f, mut to_alice, mut to_bob, _, _) = engine_fixture_with(|path, content| {
        // The shell wears nothing itself; where it hits, a blast of its hit in a sphere of 4.
        let mut shell = wearing_bullet();
        let hit = shell.projectile.as_deref().unwrap().hit.clone();
        shell.projectile.as_mut().unwrap().hit.hit.block_damage = 0;
        let prefab = prefab_key(BLAST);
        shell.spawner = Some(Box::new(Spawner {
            prefab,
            ..Spawner::default()
        }));
        let shape = Some(MeleeShape::Sphere { radius: 4.0 });
        let explosion = Explosion {
            hit,
            shape,
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        };
        let blast = Prefab {
            path: prefab_key(BLAST),
            components: vec![0x2E, 0xB2],
            explosion: Some(Box::new(explosion)),
            ..Prefab::default()
        };
        let prefabs = content.prefabs.iter().cloned().chain([shell, blast]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        // The class's throw equips to Ability1.
        let glitter = AbilityUse {
            slot_type: Some(2),
            ..zq_thrower(GLITTER, true)
        };
        let uses = [
            engine_cast(path),
            zq_thrower(BOMB, true),
            zq_thrower("item/zq/ball", false),
            glitter,
        ];
        content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
        let bomb = ItemDef {
            category: "Items".into(),
            stackable: true,
            ..ItemDef::new(BOMB)
        };
        content.items = ItemCatalog::from_items(vec![ItemDef::new(PLAZA_ITEM), bomb]).into();
    });
    // Alice holds 2 bombs in her bag and stands beside a colour block she placed.
    let (alice, server) = (f.host.members[&SessionId(1)].account, Actor::server());
    let stack = [libretrv_world::ItemStack::new(BOMB, 2)];
    f.host
        .grant_items(&mut f.store, server, "test", alice, &stack, "test")
        .unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let (.., slot) = held
        .items()
        .find(|(.., slot)| slot.item.prefab == BOMB)
        .unwrap();
    let bomb = slot.item.id.0 as i64;
    f.step(1, [40.0, 0.0, 0.0]);
    let (block, t0) = ([105, 85, 64], Instant::now());
    f.host.build(&mut f.store, SessionId(1), place(block), t0);
    wear_and_changes(&mut f, 1);
    wear_and_changes(&mut f, 2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let (game, mut actions) = (Game::new(&f, t0), Actions::default());
    // Her client's begin, throw (45 degrees down along +x, from `container`) and end of `item`, routed
    // into her inbox as the game connection routes them; what she is told at once.
    let bag = ContainerKind::Adventure.index();
    let mut throw = |f: &Fixture, item: i64, counter: i64, path: &str, container: u32| {
        let mut aim = net_event::encode_params(&[Param::Vec3f([1.0, -1.0, 0.0])]);
        aim.push(0x00);
        let name = Param::text(net_event::SET_AIM_DIRECTION_AND_FIRE);
        let (item, counter) = (Param::Int64(item), Param::Int64(counter));
        let mut own = Vec::new();
        for (event, params, component) in [
            (
                net_event::BEGIN_OR_QUEUE_INTERACTION,
                vec![item.clone(), counter.clone(), Param::text(path)],
                None,
            ),
            (
                net_event::RECEIVE_ITEM_RPC_FROM_CLIENT,
                vec![
                    item,
                    name,
                    Param::Int(57),
                    counter.clone(),
                    Param::text(aim),
                ],
                Some(container),
            ),
            (
                net_event::END_OR_QUEUE_INTERACTION,
                vec![counter, Param::text(path)],
                None,
            ),
        ] {
            let context = game.context(tokio::time::Instant::now(), component);
            let answer = actions.on_event(&context, event, &params).unwrap();
            for input in answer.draws.iter().chain(&answer.inputs) {
                push(f, input.clone(), t0);
            }
            own.extend(answer.own);
        }
        own
    };
    assert_eq!(
        throw(&f, 9_999, 1, "item/zq/ball", bag),
        [vec![protocol::cancel_interaction(41, 1)]]
    );
    // The class's throw, named by no class here, keeps its route: trvd does not cancel it.
    assert!(throw(&f, 9_998, 2, GLITTER, bag).is_empty());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let cancel = protocol::cancel_interaction(41, 2);
    assert!(!drain(&mut to_alice).contains(&cancel));
    // A throw from her build bag, which does not hold the bomb, takes none.
    let build = ContainerKind::Build.index();
    assert!(throw(&f, bomb, 3, BOMB, build).is_empty());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(BOMB), 2);
    assert!(throw(&f, bomb, 4, BOMB, bag).is_empty());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    for tick in 1..=8 {
        f.host
            .think(&mut f.store, t0 + Duration::from_millis(40 * tick));
    }
    // Her one shell's form-A spawn holds her and her third draw: the ball drew nothing, the
    // class's throw and the failed throw once each.
    let told = drain(&mut to_alice);
    let shell = prefab_key("abilities/zq/wearing_bullet");
    let spawns: Vec<(wire::WorldSpawnEntity, &RawMessage)> = told
        .iter()
        .filter_map(|m| Some((wire::WorldSpawnEntity::from_raw(m).ok()?, m)))
        .filter(|(spawn, _)| spawn.asset_path.as_deref() == Some(shell.as_str()))
        .collect();
    let [(spawn, message)] = &spawns[..] else {
        panic!("not one shell: {told:?}");
    };
    let mut draws = libretrv_world::abilities::Prediction::new(41);
    draws.next_u64();
    draws.next_u64();
    let draw = draws.next_u64() as i64;
    assert_eq!(
        (spawn.owner_entity_id, spawn.unknown_7),
        (Some(41), Some(draw))
    );
    // At f1 along the aim lifted by atan 0.4: 12 * (0.919, -0.394, 0), under f2.
    let (_, transform) = update_components(message)
        .into_iter()
        .find(|c| c.0 == 0x2E)
        .unwrap();
    let transform = libretrv_entity::ComponentView::parse_delta(0x2E, &transform).unwrap();
    assert_eq!(transform.field(3), Some(libretrv_entity::Val::F32(-10.0)));
    let velocity = transform.field(1);
    let Some(libretrv_entity::Val::Floats(velocity)) = velocity else {
        panic!("{velocity:?}");
    };
    let expected = [11.029_8, -4.727_0, 0.0];
    assert!(
        velocity
            .iter()
            .zip(expected)
            .all(|(v, e)| (v - e).abs() < 1e-3),
        "{velocity:?}"
    );
    // One bomb is left, as her bag's delta told her; the blast broke the block.
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(BOMB), 1);
    assert!(!deltas(&told, 41, 0x196).is_empty());
    // Each player gets the blast's hits, then its changes, in one map frame ...
    let one_frame = |f: &mut Fixture, session: u64| {
        let frames = drain_frames(f.maps.get_mut(&session).unwrap());
        let [frame] = &frames[..] else {
            panic!("session {session}: {} map frames", frames.len());
        };
        let (damage, changes) = wear_and_changes_in(frame);
        let hits = frame
            .iter()
            .take_while(|m| reading::parse_block_change(m).is_none());
        assert_eq!(
            hits.count(),
            damage.len(),
            "session {session}: the hits first"
        );
        (damage, changes)
    };
    for session in [1, 2] {
        let (damage, changes) = one_frame(&mut f, session);
        assert!(
            damage.len() > 1 && changes.contains(&block),
            "session {session}"
        );
    }
    // ... and the regrowth of the cells it cracked in one more.
    let regrown = t0 + Duration::from_millis(400) + tuning().wear.regrow_after;
    f.host.think(&mut f.store, regrown);
    for session in [1, 2] {
        let (damage, changes) = one_frame(&mut f, session);
        assert!(damage.len() > 1 && damage.iter().all(|d| d.1 < 0) && changes.is_empty());
    }
}

/// A throw of a creature the world does not bear keeps its item.
#[test]
fn foreign_creature_throw_keeps_item() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, AtSpawn, Effect, EffectBase, EffectDetail, InlineEffect,
        ItemCatalog, ItemDef, Prefab, Prefabs, Projectile, Ring, SpawnPrefabs, Spawner, Thrower,
        UseKind,
    };
    use libretrv_world::abilities::AbilityInput;
    use libretrv_world::mobs::CREATURE_KIND;
    const BALL: &str = "item/consumable/zq_flowerball";
    const SHELL: &str = "abilities/item/zq_flowerball_projectile";
    const POP: &str = "abilities/item/zq_flowerball_explosion";
    const SPAWN: &str = "abilities/item/zq_flowerball_spawn";
    const BUG: &str = "npc/zq_flowerbug";
    let shell = Prefab {
        path: SHELL.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile::default())),
        spawner: Some(Box::new(Spawner {
            prefab: POP.into(),
            owned: [true, true],
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    // Its impact's birth spawns a creature of no piñata's tag, whose health (0x02) leaves the
    // chain unread.
    let pop = Prefab {
        path: POP.into(),
        components: vec![0x2E, 0x140],
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "spawneffectseffect".into(),
                effects: vec![SPAWN.into()],
                prefab: None,
            }],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let ring = Ring {
        radius: 0.0,
        velocity: [0.0; 3],
        offset: [0.0; 3],
    };
    let detail = EffectDetail::Spawn(SpawnPrefabs {
        spawn_type: 1,
        place: "Ring".into(),
        ring: Some(ring),
        prefabs: vec![BUG.into()],
        ..SpawnPrefabs::default()
    });
    let base = EffectBase {
        world_check: true,
        duration: -1.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let spawn = Prefab {
        path: SPAWN.into(),
        components: vec![0x11A],
        effect: Some(Effect {
            component: 0x11A,
            base,
            detail,
        }),
        ..Prefab::default()
    };
    let bug = Prefab {
        path: BUG.into(),
        components: vec![0x02, 0x0E],
        kind: CREATURE_KIND,
        ..Prefab::default()
    };
    let throw = AbilityUse {
        path: BALL.into(),
        components: vec![0x72],
        kind: UseKind::Thrower(Thrower {
            bullet: SHELL.into(),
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
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = [shell, pop, spawn, bug].into_iter();
    content.prefabs = Prefabs::from_prefabs(prefabs.chain(content.prefabs.iter().cloned()));
    content.abilities = AbilityUses::from_uses([throw]).with_readiness(&content.prefabs);
    assert!(!content.abilities.engine_ready(BALL));
    let ball = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(BALL)
    };
    let content = content.with_items(ItemCatalog::from_items(vec![ball]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [libretrv_world::ItemStack::new(BALL, 2)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let (bag, _, slot) = held.items().find(|(.., s)| s.item.prefab == BALL).unwrap();
    let (item, container) = (slot.item.id.0, bag.index());
    drain(&mut to_alice);

    let t0 = Instant::now();
    push(&f, begin(item, 1, BALL), t0);
    let direction = [1.0, -1.0, 0.0];
    let thrown = AbilityInput::Throw {
        item,
        counter: 1,
        direction,
        container,
    };
    push(&f, thrown, t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 1)));
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(held.count_of(BALL), 2);
}

/// A grapple fires at its release, its attach holds, and a miss costs no full cooldown.
#[test]
fn grapple_fires_on_release() {
    use libretrv_content::tables::{AbilityUse, AbilityUses, AtSpawn, Effect, EffectBase};
    use libretrv_content::tables::{
        EffectDetail, GRAPPLE_USE, Grapple, GrappleAttach, InlineEffect,
    };
    use libretrv_content::tables::{Prefab, Prefabs, Spawner, UseKind, prefab_key};
    use libretrv_world::abilities::AbilityInput;
    let [hook, attach] = ["hook", "attach"].map(|name| prefab_key(&format!("abilities/zq/{name}")));
    let (mut f, mut to_alice, _to_bob, item, path) = engine_fixture_with(|path, content| {
        let base = EffectBase {
            world_check: true,
            duration: -1.0,
            player_factor: 1.0,
            unique: false,
            immunity: Vec::new(),
            removable: false,
            factor: 1.0,
        };
        let detail = EffectDetail::GrappleAttach(GrappleAttach {
            slot_types: vec![19],
            takes_off: false,
        });
        let effect = Some(Effect {
            component: 0x27E,
            base,
            detail,
        });
        let held = Prefab {
            path: format!("{attach}#0"),
            components: vec![0x27E],
            effect,
            ..Prefab::default()
        };
        let inline = vec![InlineEffect {
            class: "grappleattachedeffect".into(),
            effects: Vec::new(),
            prefab: Some(Box::new(held)),
        }];
        let spawner = Some(Box::new(Spawner {
            prefab: attach.clone(),
            ..Spawner::default()
        }));
        let at_spawn = Some(AtSpawn {
            inline,
            effects: Vec::new(),
        });
        let made = [
            Prefab {
                path: hook.clone(),
                spawner,
                ..wearing_bullet()
            },
            Prefab {
                path: attach.clone(),
                components: vec![0x2E, 0x140, 0x142],
                lifetime: Some(8.0),
                at_spawn,
                ..Prefab::default()
            },
        ];
        content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(made));
        let kind = UseKind::Grapple(Grapple {
            speed: 80.0,
            life: 0.6,
            cost: -8,
            cooldown: 6.0,
            unheld: 1.0,
            pull_speed: 35.0,
            hook: hook.clone(),
            pays_always: true,
            miss_cut: Some(0.0),
            unread: false,
        });
        let grapple = AbilityUse {
            path: prefab_key(path),
            components: vec![GRAPPLE_USE],
            slot_type: Some(19),
            kind,
            ..AbilityUse::default()
        };
        content.abilities = AbilityUses::from_uses([grapple]).with_readiness(&content.prefabs);
    });
    let t0 = Instant::now();
    let origin = [f.spawn[0], f.spawn[1] + 1.0, f.spawn[2]];
    let shot = |counter, direction| AbilityInput::Shot {
        counter,
        origin,
        direction,
    };
    let end = |counter| AbilityInput::End {
        counter,
        path: path.clone(),
        until: None,
    };
    // Each 40 ms tick from `from` to `to` (ms), the inputs of each pushed first, with what Alice
    // was told by it.
    let mut run = |f: &mut Fixture, inputs: &[(u64, AbilityInput)], from: u64, to: u64| {
        let mut told = Vec::new();
        for at in (from..=to).step_by(40) {
            let now = t0 + Duration::from_millis(at);
            for (_, input) in inputs.iter().filter(|(when, _)| *when == at) {
                push(f, input.clone(), now);
                f.host.drain_inbox(&mut f.store, SessionId(1));
            }
            f.host.think(&mut f.store, now);
            told.extend(drain(&mut to_alice).into_iter().map(|m| (at, m)));
        }
        told
    };
    let spawned =
        |told: &[(u64, RawMessage)], prefab: &str| -> Vec<(u64, wire::WorldSpawnEntity)> {
            (told.iter())
                .filter_map(|(at, m)| Some((*at, wire::WorldSpawnEntity::from_raw(m).ok()?)))
                .filter(|(_, spawn)| spawn.asset_path.as_deref() == Some(prefab))
                .collect()
        };
    let gone = |told: &[(u64, RawMessage)], spawn: &wire::WorldSpawnEntity| {
        let mut gone = told
            .iter()
            .filter(|(_, m)| reading::parse_object_despawn(m) == spawn.entity_id);
        gone.next().map(|(at, _)| *at)
    };
    let complete = protocol::cooldown_complete(41, bytes::Bytes::from(path.clone()), "", "");
    let completed = |told: &[(u64, RawMessage)]| -> Vec<u64> {
        (told.iter())
            .filter(|(_, m)| *m == complete)
            .map(|(at, _)| *at)
            .collect()
    };
    // The first: its origin and release together 1.12 s after its begin, at the ground 10 ahead.
    let down = [1.0, -0.1, 0.0];
    let inputs = [
        (0, begin(item, 1, &path)),
        (1_120, shot(1, down)),
        (1_120, end(1)),
    ];
    let told = run(&mut f, &inputs, 0, 7_200);
    let [(1_120, spawn)] = &spawned(&told, &hook)[..] else {
        panic!("not one hook at the release");
    };
    let draw = libretrv_world::abilities::Prediction::new(41).next_u64() as i64;
    assert_eq!(
        (spawn.owner_entity_id, spawn.unknown_7),
        (Some(41), Some(draw))
    );
    let [(held, at)] = &spawned(&told, &attach)[..] else {
        panic!("not one attach");
    };
    assert!((1_120..=1_120 + 125 + 40).contains(held), "{held}");
    let carrier = b"abilities/npc/affixes/affix";
    assert!(at.owner_entity_id.is_none() && at.entity.windows(27).any(|w| w == carrier));
    assert_eq!(gone(&told, spawn), Some(held + 40));
    // Within a tick of 6 s after the release: a start's tick takes its whole step.
    let [done] = completed(&told)[..] else {
        panic!("not one completion");
    };
    assert!((7_080..=7_120).contains(&done), "{done}");
    // A release with no origin: its origin 0.6 s after it fires nothing.
    let inputs = [
        (7_400, begin(item, 2, &path)),
        (7_600, end(2)),
        (8_200, shot(2, down)),
    ];
    let told = run(&mut f, &inputs, 7_240, 8_400);
    assert!(spawned(&told, &hook).is_empty());
    assert_eq!(completed(&told), [8_120]);
    // Into open air: its hook goes at its life, its cooldown at the first tick past 1 s after its
    // fire.
    let up = [0.0, 1.0, 0.0];
    let inputs = [
        (8_800, begin(item, 3, &path)),
        (9_000, shot(3, up)),
        (9_000, end(3)),
    ];
    let told = run(&mut f, &inputs, 8_440, 10_200);
    let [(9_000, spawn)] = &spawned(&told, &hook)[..] else {
        panic!("not one hook at the release");
    };
    assert_eq!(gone(&told, spawn), Some(9_640));
    assert!(spawned(&told, &attach).is_empty());
    assert_eq!(completed(&told), [10_040]);
}
