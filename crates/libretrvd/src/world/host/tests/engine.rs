//! The ability engine through the inbox.

use super::*;

/// A host whose content runs the first ability of a new player's bar on the engine as
/// [`engine_cast`]. Alice (session 1, entity 41) and Bob (session 2) are in the hub.
/// Returns the fixture, their outboxes and the ability's item id and path.
fn engine_fixture() -> (Fixture, OutboxReader, OutboxReader, u64, String) {
    use libretrv_content::tables::{AbilityUses, Prefabs};
    engine_fixture_with(|path, content| {
        content.abilities =
            AbilityUses::from_uses([engine_cast(path)]).with_readiness(&Prefabs::default());
    })
}

/// The 0x112 start of the ability at `path` as [`engine_cast`] makes it: 0.5 s, its one charge
/// spent, the map holding it alone.
fn cast_cooldown_started(path: &str) -> RawMessage {
    let path = libretrv_content::tables::prefab_key(path);
    let entry = protocol::CooldownEntry {
        path: &path,
        duration: 0.5,
        vfx: "$VFX_TEST_READY",
        sound: "$SFX_TEST_READY",
        remaining: 0.5,
        charges: 0,
        max_charges: 1,
        no_reduction: false,
    };
    protocol::cooldowns_update(41, &[protocol::CooldownChange::Started(entry)], 1)
}

/// An engine begin spends energy and starts a cooldown that completes; a begin during it is
/// refused at its deadline; and the inbox drains in order, cancelling a begin off the bar.
#[test]
fn begin_spends_cools_drains() {
    let (mut f, mut to_alice, mut to_bob, item, path) = engine_fixture();
    let t0 = Instant::now();
    push(&f, begin(item, 1, &path), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    // The owner alone gets its energy, the whole number after the cost, and its cooldown's
    // whole entry; the others see the interaction begin.
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::set_combat_energy_local(41, 90)));
    assert!(told.contains(&cast_cooldown_started(&path)));
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, item as i64)));
    assert!(!seen.contains(&protocol::set_combat_energy_local(41, 90)));
    // At the first tick past its 0.5 s: the ready VFX and sound, then the entry gone.
    let mut at = t0;
    while at < t0 + Duration::from_millis(480) {
        f.host.think(&mut f.store, at);
        at += Duration::from_millis(40);
    }
    let path_key = libretrv_content::tables::prefab_key(&path);
    let complete = protocol::cooldown_complete(
        41,
        bytes::Bytes::from(path_key.clone()),
        "$VFX_TEST_READY",
        "$SFX_TEST_READY",
    );
    assert!(
        !drain(&mut to_alice).contains(&complete),
        "not before its end"
    );
    f.host.think(&mut f.store, t0 + Duration::from_millis(520));
    let removed =
        protocol::cooldowns_update(41, &[protocol::CooldownChange::Removed(&path_key)], 0);
    let told = drain(&mut to_alice);
    let at = told
        .iter()
        .position(|message| *message == complete)
        .unwrap();
    assert_eq!(told.get(at + 1), Some(&removed));
    assert!(!drain(&mut to_bob).contains(&complete));
    let (mut f, mut to_alice, _to_bob, item, path) = engine_fixture();
    let t0 = Instant::now();
    f.host.think(&mut f.store, t0);
    push(&f, begin(item, 1, &path), t0);
    let end = libretrv_world::abilities::AbilityInput::End {
        counter: 1,
        path: path.clone(),
        until: None,
    };
    push(&f, end, t0);
    // 0.1 s later, with 0.4 s of the cooldown left: queued, its deadline 0.2 s on.
    push(&f, begin(item, 2, &path), t0 + Duration::from_millis(100));
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let cancel = protocol::cancel_interaction(41, 2);
    let mut at = t0 + Duration::from_millis(40);
    while at <= t0 + Duration::from_millis(280) {
        f.host.think(&mut f.store, at);
        at += Duration::from_millis(40);
    }
    assert!(
        !drain(&mut to_alice).contains(&cancel),
        "still within its deadline"
    );
    f.host.think(&mut f.store, t0 + Duration::from_millis(320));
    assert!(drain(&mut to_alice).contains(&cancel));
    let (mut f, mut to_alice, _to_bob, item, path) = engine_fixture();
    let t0 = Instant::now();
    // The first post was dropped (the relay bound full): its input waits in the inbox. It names
    // an item that is not the ability on the bar.
    push(&f, begin(item + 77, 5, &path), t0);
    // The next one comes, and its drain takes both, in their order.
    push(&f, begin(item, 6, &path), t0 + Duration::from_millis(10));
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let told = drain(&mut to_alice);
    let cancel = told
        .iter()
        .position(|message| *message == protocol::cancel_interaction(41, 5));
    let spent = told
        .iter()
        .position(|message| *message == protocol::set_combat_energy_local(41, 90));
    assert!(cancel.is_some() && spent.is_some());
    assert!(
        cancel < spent,
        "the cancel of the first, then the second's start"
    );
    assert!(f.host.inbox(SessionId(1)).unwrap().take().is_empty());
}

/// A click on a removable effect's icon ends it with its children and nothing else.
#[test]
fn icon_click_ends_effect_tree() {
    use libretrv_content::tables::{
        APPLY_EFFECTS_COMPONENT, AbilityUses, ApplyEffects, BARE_EFFECT_COMPONENT, EffectDetail,
        Prefabs, REMOVABLE_COMPONENT, UseKind, prefab_key,
    };
    let [p, d, s, q] =
        ["ghost", "drain", "stats", "other"].map(|name| format!("abilities/zq/{name}"));
    let effect = |path: &str, component, removable, detail| {
        let mut made = effect_prefab(path, vec![component, REMOVABLE_COMPONENT], -1.0, detail);
        made.effect.as_mut().unwrap().base.removable = removable;
        made
    };
    let (mut f, mut to_alice, mut to_bob, item, path) = engine_fixture_with(|path, content| {
        let list = EffectDetail::Apply(ApplyEffects {
            effects: vec![prefab_key(&d), prefab_key(&s)],
            field_7: vec![prefab_key(&d)],
            held: true,
            ends_children: true,
            to_owner: false,
            ends_at_begin: false,
            delay: 0.0,
            icon: "ui/zq/ghost.png".into(),
        });
        let bare = |path: &str| {
            let mut bare = effect(path, BARE_EFFECT_COMPONENT, false, EffectDetail::Bare);
            // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
            bare.components.push(0x2C);
            bare
        };
        let made = [
            effect(&p, APPLY_EFFECTS_COMPONENT, true, list),
            bare(&d),
            bare(&s),
            bare(&q),
        ];
        content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(made));
        let mut cast = engine_cast(path);
        if let UseKind::SelfCast(own) = &mut cast.kind {
            own.effects = vec![prefab_key(&p), prefab_key(&q)];
        }
        content.abilities = AbilityUses::from_uses([cast]).with_readiness(&content.prefabs);
    });
    push(&f, begin(item, 1, &path), Instant::now());
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let (added, _) = f1_changes(&drain(&mut to_alice), 41);
    drain(&mut to_bob);
    let id = |path: &String| {
        let key = prefab_key(path);
        added
            .iter()
            .find(|(_, prefab, ..)| *prefab == key)
            .unwrap()
            .0
    };
    let [p, d, s, q] = [&p, &d, &s, &q].map(id);
    for other in [q, p + 100] {
        f.host.click_off(&mut f.store, SessionId(1), other as i64);
        for to in [&mut to_alice, &mut to_bob] {
            assert_eq!(f1_changes(&drain(to), 41), (vec![], vec![]));
        }
    }
    f.host.click_off(&mut f.store, SessionId(1), p as i64);
    let mut ended = vec![p, d, s];
    ended.sort_unstable();
    for to in [&mut to_alice, &mut to_bob] {
        let (added, mut removed) = f1_changes(&drain(to), 41);
        removed.sort_unstable();
        assert_eq!((added, removed), (vec![], ended.clone()));
    }
}

/// An engine hit that wears blocks out takes them away, tells them whole and fills the build bag.
#[test]
fn worn_out_blocks_are_removed() {
    use super::super::outbox::FRAME_MESSAGES;
    use libretrv_content::tables::{AbilityUses, ItemCatalog, ItemDef, Prefabs};
    let (mut f, mut to_alice, mut to_bob, item, path) = engine_fixture_with(|path, content| {
        let prefabs = content.prefabs.iter().cloned().chain([wearing_bullet()]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
        content.abilities =
            AbilityUses::from_uses([engine_shooter(path)]).with_readiness(&content.prefabs);
        // The colour block's own item, which breaking it gives.
        let block = ItemDef {
            category: "Blocks".into(),
            ..ItemDef::new(PLAZA_ITEM)
        };
        content.items = ItemCatalog::from_items(vec![block]).into();
    });
    // Alice places a colour block (50 to wear) on the flat ground beside her.
    f.step(1, [40.0, 0.0, 0.0]);
    let block = [105, 85, 64];
    let t0 = Instant::now();
    f.host.build(&mut f.store, SessionId(1), place(block), t0);
    for session in [1, 2] {
        assert_eq!(wear_and_changes(&mut f, session).1, [block]);
    }
    drain(&mut to_alice);
    drain(&mut to_bob);
    // She shoots it from beside it: its bullet's hit of 80 wears it out at once.
    push(&f, begin(item, 1, &path), t0);
    let shot = libretrv_world::abilities::AbilityInput::Shot {
        counter: 1,
        origin: [103.5, 85.5, 64.5],
        direction: [1.0, 0.0, 0.0],
    };
    push(&f, shot, t0 + Duration::from_millis(10));
    f.host.drain_inbox(&mut f.store, SessionId(1));
    for tick in 1..=5 {
        f.host
            .think(&mut f.store, t0 + Duration::from_millis(40 * tick));
    }
    for session in [1, 2] {
        let messages = drain(f.maps.get_mut(&session).unwrap());
        assert_eq!(
            wear_and_changes_in(&messages),
            (vec![(block, 50, Some(200), Some(41))], vec![block]),
            "session {session}"
        );
        // The last hit comes before the change.
        let hit = messages
            .iter()
            .position(|m| wire::MapdataBlockDamage::from_raw(m).is_ok());
        let change = messages
            .iter()
            .position(|m| reading::parse_block_change(m).is_some());
        assert!(hit < change, "session {session}");
    }
    // Its item reaches Alice's build bag in one delta; nobody sees a cube of trvd's.
    let cubes = |messages: &[RawMessage]| {
        messages
            .iter()
            .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
            .filter(|spawn| {
                let item = PLAZA_ITEM.as_bytes();
                spawn.entity.windows(item.len()).any(|bytes| bytes == item)
            })
            .count()
    };
    let (alice, bob) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!((cubes(&alice), cubes(&bob)), (0, 0));
    assert_eq!(deltas(&alice, 41, 0x192).len(), 1);
    // The one she placed from her starter stack is back.
    let held = f.host.registry.inventory(SessionId(1)).unwrap();
    let starter = u64::from(crate::world::content::STARTER_BLOCK_COUNT);
    assert_eq!(held.count_of(PLAZA_ITEM), starter);
    // A blast that wears out 1,331 blocks in one tick, as `item/testbomb` broke some 1,300 in the
    // hub, reaches its hitter in frames of at most FRAME_MESSAGES, both connections open.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(f.maps.get_mut(&1).unwrap());
    let tool = BlockTool {
        power: 300,
        damage: 1000,
        damage_type: 3,
    };
    let cube: Vec<[i32; 3]> = (98..109)
        .flat_map(|x| (74..85).flat_map(move |y| (59..70).map(move |z| [x, y, z])))
        .collect();
    let worn = cube.iter().map(|&pos| Outgoing {
        to: SessionId(1),
        event: WorldEvent::BlockWornOut {
            pos: build::block_pos(pos),
            tool,
        },
    });
    f.host
        .route_engine(&mut f.store, worn.collect(), Instant::now());
    let map = f.maps.get_mut(&1).unwrap();
    let frames = drain_frames(map);
    assert!(!map.fell_behind().is_cancelled() && !to_alice.fell_behind().is_cancelled());
    assert!(frames.iter().all(|frame| frame.len() <= FRAME_MESSAGES));
    let shown: HashSet<[i32; 3]> = frames
        .iter()
        .flat_map(|frame| wear_and_changes_in(frame).1)
        .collect();
    assert!(cube.iter().all(|cell| shown.contains(cell)));
}
