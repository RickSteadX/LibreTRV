//! Pickers: what a weapon's type plays and what the engine runs.

use super::*;

/// The running cooldowns `messages` change on `own`'s 0x112 (op 2), each by path with its f5 and f6.
fn cooldown_changes(messages: &[RawMessage], own: u64) -> Vec<(String, Option<f64>, Option<i64>)> {
    use libretrv_entity::{Change, ComponentView, Val};
    let patch = |body: Vec<u8>| {
        ComponentView::parse_delta(0x112, &body)
            .unwrap()
            .named_patch(0, 2)
    };
    let entries = deltas(messages, own, 0x112).into_iter().filter_map(patch);
    let changes = entries.flat_map(|patch| patch.entries);
    let changes = changes.filter_map(|(path, change)| match change {
        Change::Update(Val::Obj(entry)) => {
            let remaining = match entry.get(0, 5) {
                Some(Val::F64(remaining)) => Some(*remaining),
                _ => None,
            };
            let charges = match entry.get(0, 6) {
                Some(Val::Int(charges)) => Some(*charges),
                _ => None,
            };
            Some((path, remaining, charges))
        }
        _ => None,
    });
    changes.collect()
}

/// How many whole slots of the bar's updates `bodies` write each of `plays` as an override.
fn bar_overrides(bodies: &[Vec<u8>], plays: [u8; 3]) -> [usize; 3] {
    plays.map(|zigzag| {
        let written = [0xc4, 0x02, 0x04, 0x1e, 0x00, zigzag, 0x1e];
        let held = |body: &Vec<u8>| body.windows(7).filter(|w| *w == written).count();
        bodies.iter().map(held).sum()
    })
}

/// A weapon's type sets what the pickers play, and the bar says so.
#[test]
fn weapon_type_sets_picker_play() {
    let (mut f, mut to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let equip = |f: &mut Fixture, prefab: &str| {
        f.host
            .equip_prefab(&mut f.store, alice, prefab)
            .expect("the equip");
    };
    let quiet = |to_alice: &mut OutboxReader, to_bob: &mut OutboxReader| {
        assert!(deltas(&drain(to_alice), 41, 0x194).is_empty());
        assert!(deltas(&drain(to_bob), 41, 0x194).is_empty());
    };
    let picks =
        |zigzags: [u8; 3]| zigzags.map(|zigzag| vec![(0x144, vec![0x1e, 0x00, zigzag, 0x1e])]);
    let [bow, blade, blade_2] = PICKER_WEAPONS.map(|(path, _)| path);
    let (at_bow, at_blade) = ([36, 46, 102], [38, 78, 104]);
    // The prefabs already play the bow's.
    equip(&mut f, bow);
    quiet(&mut to_alice, &mut to_bob);
    // The blade: the patches follow the equip's own update in its frame.
    equip(&mut f, blade);
    let frames = drain_frames(&mut to_alice);
    let frame = frames
        .iter()
        .find(|frame| !deltas(frame, 41, 0x194).is_empty())
        .expect("the bar's update");
    assert!(!deltas(frame, 41, 0x84).is_empty(), "not the equip's frame");
    assert_eq!(bar_patches(frame), picks(at_blade));
    let body = &deltas(frame, 41, 0x194)[0];
    let nine = [0x01, 0x00, 0xc4, 0x02, 0x04, 0x1e, 0x00, 38, 0x1e];
    assert!(body.windows(9).any(|window| window == nine));
    assert_eq!(bar_patches(&drain(&mut to_bob)), [vec![], vec![], vec![]]);
    // The same type, then no weapon.
    equip(&mut f, blade_2);
    quiet(&mut to_alice, &mut to_bob);
    let weapon_slot = 700 + 16 * 6 + 3;
    f.host
        .equip_request(&mut f.store, alice, weapon_slot, EquipRequest::Unequip)
        .unwrap();
    quiet(&mut to_alice, &mut to_bob);
    // Back to the bow: the value is written, though it is the default.
    equip(&mut f, bow);
    assert_eq!(bar_patches(&drain(&mut to_alice)), picks(at_bow));
    assert_eq!(bar_patches(&drain(&mut to_bob)), [vec![], vec![], vec![]]);
    equip(&mut f, blade);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The knight, with the other blade.
    f.host
        .purchase_class(&mut f.store, alice, "knight")
        .unwrap();
    equip(&mut f, blade_2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Back in the class with its blade, each whole slot says so; with a bow, none does. The
    // switch answers its owner with its bodies, and the others get theirs.
    let own_bar = |switch: &ClassSwitch| -> Vec<Vec<u8>> {
        let bars = switch.own.iter().filter(|(wire, _)| *wire == 0x194);
        bars.map(|(_, body)| body.clone()).collect()
    };
    let switch = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    assert_eq!(bar_overrides(&own_bar(&switch), at_blade), [1, 1, 1]);
    let seen = drain(&mut to_bob);
    let bars = deltas(&seen, 41, 0x194);
    assert_eq!(bar_overrides(&bars, at_blade), [1, 1, 1]);
    // The worn 0x224s are told with their tags alone.
    let (added, _) = f1_changes(&seen, 41);
    let forms: Vec<&Vec<u64>> = added.iter().map(|(_, _, wires, _)| wires).collect();
    assert_eq!(forms, [&[libretrv_entity::wires::TAGS]; 3]);
    // So does the whole player a newcomer is shown.
    let carol = f.account("Carol");
    let (mut to_carol, direct) = f.join(3, carol, 43);
    let shown: Vec<Vec<u8>> = drain(&mut to_carol)
        .iter()
        .chain(&direct)
        .filter(|message| message.type_id == wire::WorldPlayerFullData::TYPE_ID)
        .filter(|message| reading::parse_player_full_data(message).unwrap().entity == 41)
        .map(shown_blob)
        .collect();
    assert_eq!(bar_overrides(&shown, at_blade), [1, 1, 1]);
    equip(&mut f, bow);
    f.host.switch_class(&mut f.store, alice, 0).unwrap();
    drain(&mut to_bob);
    let switch = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    assert_eq!(bar_overrides(&own_bar(&switch), at_bow), [0, 0, 0]);
    let seen = deltas(&drain(&mut to_bob), 41, 0x194);
    assert_eq!(bar_overrides(&seen, at_bow), [0, 0, 0]);
}

/// How many of `messages` spawn the picked shooter's bullet.
fn bullets(messages: &[RawMessage]) -> usize {
    let shell = libretrv_content::tables::prefab_key("abilities/zq/wearing_bullet");
    let spawns = messages
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
    spawns
        .filter(|spawn| spawn.asset_path.as_deref() == Some(&shell))
        .count()
}

/// [`picker_fixture_with`] `unready`, Alice's client, and her weapon [`PICKER_WEAPONS`]`[weapon]`
/// equipped, the outboxes drained.
fn armed(weapon: usize, unready: bool) -> (Fixture, OutboxReader, OutboxReader, PickerClient) {
    let (mut f, mut to_alice, mut to_bob) = picker_fixture_with(unready);
    let client = PickerClient::new(&f);
    let weapon = PICKER_WEAPONS[weapon].0;
    f.host
        .equip_prefab(&mut f.store, SessionId(1), weapon)
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    (f, to_alice, to_bob, client)
}

/// A picker's picks fire, swing and key what the engine runs, by the ids they play.
#[test]
fn picks_run_by_played_ids() {
    use libretrv_entity::{Change, ComponentView, UpdateView, Val};
    use libretrv_world::abilities::Prediction;
    let (mut f, mut to_alice, _, mut client) = armed(0, true);
    let blade = PICKER_WEAPONS[1].0;
    let rang = bar_id(&f, "abilities/zq/rang");
    client.begin(&mut f, rang, 1, "abilities/zq/rang");
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 1)));
    f.host
        .equip_prefab(&mut f.store, SessionId(1), blade)
        .unwrap();
    drain(&mut to_alice);
    let basic = bar_id(&f, "abilities/zq/basic");
    let swings = f.host.picked_swings(
        SessionId(1),
        basic as i64,
        b"abilities/zq/basic",
        Instant::now(),
    );
    assert!(swings.is_none());
    client.begin(&mut f, basic, 2, "abilities/zq/basic");
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 2)));
    // The picked bomb's stock and mask.
    let (mut f, mut to_alice, _, mut client) = armed(0, false);
    let (picker, bomb) = (bar_id(&f, "abilities/zq/bomb"), bar_id(&f, PICKED_BOMB));
    client.begin(&mut f, picker, 1, "abilities/zq/bomb");
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, 1, &aim);
    let told = drain(&mut to_alice);
    let body = &deltas(&told, 41, 0x112)[0];
    let delta = ComponentView::parse_delta(0x112, body).unwrap();
    let patch = delta.named_patch(0, 2).unwrap();
    let Change::Replace(Val::Obj(entry)) = &patch.entries[0].1 else {
        panic!("{patch:?}");
    };
    assert_eq!(
        (entry.get(0, 6), entry.get(0, 7)),
        (Some(&Val::Int(4)), Some(&Val::Int(5)))
    );
    let spawn = told
        .iter()
        .find_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
        .unwrap();
    let overrides = UpdateView::parse(&spawn.entity).unwrap();
    assert_eq!(
        overrides.component(0xae).unwrap().field(6),
        Some(Val::Int(1))
    );
    // A second throw spends a charge of the live entry: what changed, not the entry anew.
    client.end(&mut f, 1);
    client.begin(&mut f, picker, 2, "abilities/zq/bomb");
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, 2, &aim);
    let told = drain(&mut to_alice);
    assert!(cooldowns_started(&told, 41).is_empty());
    assert_eq!(
        cooldown_changes(&told, 41),
        [(prefab_key(PICKED_BOMB), Some(20.0), Some(3))]
    );
    // The cuts.
    let (mut f, mut to_alice, mut to_bob, mut client) = armed(0, false);
    let alice = SessionId(1);
    let (picker, bomb) = (bar_id(&f, "abilities/zq/bomb"), bar_id(&f, PICKED_BOMB));
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    for counter in 1..=2 {
        client.begin(&mut f, picker, counter, "abilities/zq/bomb");
        client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, counter, &aim);
        client.end(&mut f, counter);
    }
    let path = prefab_key(PICKED_BOMB);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host
        .text_key(&mut f.store, alice, CUT_KEY, Instant::now());
    assert_eq!(
        cooldown_changes(&drain(&mut to_alice), 41),
        [(path.clone(), Some(19.0), None)]
    );
    f.host
        .text_key(&mut f.store, alice, DEEP_CUT_KEY, Instant::now());
    assert!(cooldown_changes(&drain(&mut to_alice), 41).is_empty());
    f.host.think(&mut f.store, Instant::now());
    assert_eq!(
        cooldown_changes(&drain(&mut to_alice), 41),
        [(path, Some(20.0), Some(4))]
    );
    assert!(deltas(&drain(&mut to_bob), 41, 0x112).is_empty());
    // The fan.
    let (mut f, mut to_alice, _, mut client) = armed(0, false);
    let (picker, fan) = (bar_id(&f, "abilities/zq/rang"), bar_id(&f, PICKED_RANG));
    let shot = [
        Param::Vec3f([103.5, 86.0, 64.5]),
        Param::Vec3f([0.0, 0.0, 1.0]),
    ];
    let mut draws = Prediction::new(41);
    client.rpc(&mut f, "SetProjectileOrigin", 382, fan, 0, &shot);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    (0..3).for_each(|_| {
        draws.next_u64();
    });
    client.begin(&mut f, picker, 1, "abilities/zq/rang");
    client.rpc(&mut f, "SetProjectileOrigin", 382, picker, 1, &shot);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    client.rpc(&mut f, "SetProjectileOrigin", 382, fan, 1, &shot);
    let told = drain(&mut to_alice);
    let shell = libretrv_content::tables::prefab_key("abilities/zq/wearing_bullet");
    let spawns = told
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok())
        .filter(|spawn| spawn.asset_path.as_deref() == Some(shell.as_str()));
    let fired: Vec<Option<i64>> = spawns.map(|spawn| spawn.unknown_7).collect();
    let expected: Vec<Option<i64>> = (0..3).map(|_| Some(draws.next_u64() as i64)).collect();
    assert_eq!(fired, expected);
    // The bow's shooter under its picker.
    let (mut f, mut to_alice, mut to_bob, mut client) = armed(0, false);
    let (picker, shooter) = (bar_id(&f, "abilities/zq/basic"), bar_id(&f, PICKED_BOW));
    let (cancelled, begun) = (
        |counter| protocol::cancel_interaction(41, counter),
        protocol::begin_interaction(41, picker as i64),
    );
    client.begin(&mut f, picker, 1, "abilities/zq/basic");
    client.verify(&mut f, picker, 1, 18);
    client.shoot(&mut f, shooter, 1);
    let told = drain(&mut to_alice);
    assert_eq!(bullets(&told), 1);
    assert!(!told.contains(&cancelled(1)));
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&begun));
    client.verify(&mut f, picker, 1, 19);
    assert!(drain(&mut to_alice).contains(&cancelled(1)));
    assert!(drain(&mut to_bob).contains(&cancelled(1)));
    client.shoot(&mut f, shooter, 1);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    // A picked throw fires by the id of what its picker plays, by no other.
    let (bomb_picker, bomb) = (bar_id(&f, "abilities/zq/bomb"), bar_id(&f, PICKED_BOMB));
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    client.begin(&mut f, bomb_picker, 2, "abilities/zq/bomb");
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb_picker, 2, &aim);
    assert_eq!(bullets(&drain(&mut to_alice)), 0);
    client.rpc(&mut f, "SetAimDirectionAndFire", 57, bomb, 2, &aim);
    assert_eq!(bullets(&drain(&mut to_alice)), 1);
    client.end(&mut f, 2);
    drain(&mut to_bob);
    // A class switch starts the boomerang picker's cooldown, which holds its bow back, however
    // ready the bow's own is, until its begin's deadline.
    f.host
        .purchase_class(&mut f.store, SessionId(1), "knight")
        .unwrap();
    f.host.switch_class(&mut f.store, SessionId(1), 16).unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let rang = bar_id(&f, "abilities/zq/rang");
    client.begin(&mut f, rang, 3, "abilities/zq/rang");
    assert!(drain(&mut to_bob).is_empty());
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(400));
    assert!(drain(&mut to_alice).contains(&cancelled(3)));
    // Unarmed, the shooter is refused to its owner.
    let picker = bar_id(&f, "abilities/zq/basic");
    let weapon_slot = 700 + 16 * 6 + 3;
    f.host
        .equip_request(
            &mut f.store,
            SessionId(1),
            weapon_slot,
            EquipRequest::Unequip,
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    client.begin(&mut f, picker, 4, "abilities/zq/basic");
    assert!(drain(&mut to_alice).contains(&cancelled(4)));
    assert!(drain(&mut to_bob).is_empty());
    // The keys: a swing's plan holds the keys a 0x278 names, worn or not; what a key throws from a
    // ring goes to everyone; a familiar's slot hide is told.
    let (mut f, _to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let keys = |f: &mut Fixture| {
        let plan = f
            .host
            .swing_plan(alice, PICKED_BLADE.as_bytes(), Instant::now());
        plan.unwrap().variants.remove(0).keys
    };
    assert_eq!(keys(&mut f), [(0.1, PICKED_KEY.to_owned())]);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    assert_eq!(keys(&mut f), [(0.1, PICKED_KEY.to_owned())]);
    drain(&mut to_bob);
    f.host
        .text_key(&mut f.store, alice, PICKED_KEY, Instant::now());
    assert!(!drain(&mut to_bob).is_empty());
    // What a key throws.
    let (mut f, _to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    drain(&mut to_bob);
    f.host
        .text_key(&mut f.store, alice, FLING_KEY, Instant::now());
    let spawn = drain(&mut to_bob)
        .iter()
        .find_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
        .expect("the spawn");
    assert_eq!(spawn.asset_path.as_deref(), Some(FLUNG));
    let view = libretrv_entity::UpdateView::parse(&spawn.entity).unwrap();
    let transform = view.component(libretrv_entity::wires::TRANSFORM).unwrap();
    assert_eq!(transform.fields(0), [0, 1, 6]);
    assert!(view.component(0x162).unwrap().get(0, 5).is_some());
    // The familiar.
    let (mut f, mut to_alice, mut to_bob) = picker_fixture();
    let alice = SessionId(1);
    let spawned = |messages: &[RawMessage]| -> Vec<u64> {
        let spawns = messages
            .iter()
            .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok());
        spawns
            .filter(|spawn| spawn.asset_path.as_deref() == Some(FAMILIAR_NPC))
            .filter_map(|spawn| spawn.entity_id)
            .collect()
    };
    f.host.think(&mut f.store, Instant::now());
    let seen = spawned(&drain(&mut to_bob));
    assert_eq!(spawned(&drain(&mut to_alice)), seen);
    // Alice's, then Bob's own.
    let [fairy, _] = seen[..] else {
        panic!("a familiar each: {seen:?}");
    };
    let worn = vec![(1, prefab_key(KEYS_CHARM)), (2, prefab_key(FAMILIAR))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    f.host
        .text_key(&mut f.store, alice, HIDE_KEY, Instant::now());
    assert!(drain(&mut to_bob).contains(&protocol::slot_hide_update(41, 28, 1)));
    f.host.think(&mut f.store, Instant::now());
    let gone = drain(&mut to_bob);
    let gone = gone
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityPosition::TYPE_ID)
        .filter_map(|m| u64::try_from(m.field(0)?.value.as_int()?).ok());
    assert_eq!(gone.collect::<Vec<_>>(), [fairy]);
    // A blade's picks: the begin swings as the blade with the blade's damage
    // until the blade comes off, a `VerifySlot` of another slot or a stun's deadline cancels it.
    let (mut f, mut to_alice, mut to_bob, mut client) = armed(1, false);
    let (alice, weapon_slot) = (SessionId(1), 700 + 16 * 6 + 3);
    f.host.set_player_health(1000.0);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let picker = bar_id(&f, "abilities/zq/basic");
    let due = tokio::time::Instant::now() + Duration::from_secs(1);
    client.begin(&mut f, picker, 1, "abilities/zq/basic");
    client.verify(&mut f, picker, 1, 19);
    assert!(drain(&mut to_bob).contains(&protocol::begin_interaction(41, picker as i64)));
    assert!(drain(&mut to_alice).is_empty());
    let attack = client.actions.attacks(due).remove(0);
    let path = attack.ability.clone().unwrap();
    assert_eq!(&path[..], PICKED_BLADE.as_bytes());
    let hits = f.host.strike(
        &mut f.store,
        alice,
        attack.strike,
        Some(&path),
        Instant::now(),
    );
    assert_eq!(hits, 1);
    let bobs = drain_frames(&mut to_bob);
    let health = bobs.iter().flatten().find_map(set_health);
    assert_eq!(health, Some((42, 1000 - 500)));
    client.end(&mut f, 1);
    assert!(drain(&mut to_bob).contains(&protocol::end_interaction(41)));
    drain(&mut to_alice);
    // The blade comes off mid-use: cancelled for all, and no more swings.
    let cancelled = |counter| protocol::cancel_interaction(41, counter);
    let inbox = f.host.inbox(alice).unwrap();
    client.begin(&mut f, picker, 2, "abilities/zq/basic");
    f.host
        .equip_request(&mut f.store, alice, weapon_slot, EquipRequest::Unequip)
        .unwrap();
    assert!(drain(&mut to_alice).contains(&cancelled(2)));
    assert!(drain(&mut to_bob).contains(&cancelled(2)));
    assert_eq!(inbox.take_stopped(), [2]);
    client.actions.stop_swings(2);
    assert!(client.actions.attacks(due).is_empty());
    // Unarmed it still swings on its last pick, until a VerifySlot against it.
    client.begin(&mut f, picker, 3, "abilities/zq/basic");
    assert!(!drain(&mut to_bob).is_empty());
    client.verify(&mut f, picker, 3, 18);
    assert!(drain(&mut to_alice).contains(&cancelled(3)));
    assert!(drain(&mut to_bob).contains(&cancelled(3)));
    assert_eq!(inbox.take_stopped(), [3]);
    // Armed again, another blade of the type taking its slot cancels too.
    let [_, _, other] = PICKER_WEAPONS.map(|(path, _)| path);
    f.host
        .equip_request(&mut f.store, alice, weapon_slot, EquipRequest::Equip)
        .unwrap();
    drain(&mut to_alice);
    client.begin(&mut f, picker, 4, "abilities/zq/basic");
    f.host.equip_prefab(&mut f.store, alice, other).unwrap();
    assert!(drain(&mut to_alice).contains(&cancelled(4)));
    assert_eq!(inbox.take_stopped(), [4]);
    // An admin taking the blade cancels too: the client cancels its own at the removal and sends
    // no end, so nothing else would stop the swings.
    let account = f.host.members.get(&alice).unwrap().account;
    client.begin(&mut f, picker, 5, "abilities/zq/basic");
    f.host
        .take_items(
            &mut f.store,
            Actor::server(),
            account,
            ContainerKind::Class,
            16 * 6 + 3,
            None,
        )
        .unwrap();
    assert!(drain(&mut to_alice).contains(&cancelled(5)));
    assert!(drain(&mut to_bob).contains(&cancelled(5)));
    assert_eq!(inbox.take_stopped(), [5]);
    // Stunned.
    let (mut f, mut to_alice, _, mut client) = armed(1, false);
    let worn = vec![(1, prefab_key(KEYS_CHARM))];
    f.host
        .registry
        .wear(alice, worn, Vec::new(), Instant::now());
    f.host
        .text_key(&mut f.store, alice, STUN_KEY, Instant::now());
    let picker = bar_id(&f, "abilities/zq/basic");
    let inbox = f.host.inbox(alice).unwrap();
    client.begin(&mut f, picker, 1, "abilities/zq/basic");
    assert!(inbox.take_stopped().is_empty());
    drain(&mut to_alice);
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(400));
    let cancel = protocol::cancel_interaction(41, 1);
    assert!(drain(&mut to_alice).contains(&cancel));
    assert_eq!(inbox.take_stopped(), [1]);
}
