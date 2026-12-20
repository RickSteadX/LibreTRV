//! Fuel pools.

use super::*;

/// A fuel pool tells everyone each change, in the captures' form, and a newcomer its pools.
#[test]
fn fuel_pool_changes_broadcast() {
    use libretrv_content::tables::{
        AbilityUses, EffectDetail, FUEL_CHANGE_COMPONENT, FuelDef, FuelDefs, FuelMode, Prefabs,
    };
    use libretrv_entity::{EntityView, Val};
    use libretrv_world::abilities::AbilityInput;
    use std::slice;
    // A new player's first two bar items cast a 0x20C {2, +1} and one {2, -1}.
    let bar = new_bar();
    let [(gain, gain_item), (loss, loss_item)] = [bar[0].clone(), bar[1].clone()];
    let fuel = |path, amount| {
        let fuel = EffectDetail::Fuel { kind: 2, amount };
        effect_prefab(path, vec![FUEL_CHANGE_COMPONENT], f32::MIN, fuel)
    };
    let cast = |path: &str, effect| free_cast(path, None, &[effect]);
    let mut content = (*tables::placeholder()).clone();
    let added = [fuel("zq/gain", 1.0), fuel("zq/loss", -1.0)];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    let uses = [cast(&gain, "zq/gain"), cast(&loss, "zq/loss")];
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    // Made-up definitions as the install's dragonpower, shuriken and flask.
    let def = |max, mode, rate, flag| FuelDef {
        max,
        mode,
        rate,
        flags: vec![flag],
    };
    let (keep, reset) = (FuelMode::Keep, FuelMode::Reset);
    let defs = [
        def(6.0, keep, 0.0, 1),
        def(3.0, reset, 10.0, 1),
        def(1e5, keep, 0.0, 2),
    ];
    content.fuels = FuelDefs::from_defs((1..).zip(defs));
    let (mut f, mut to_alice, mut to_bob, _) = two_players(synthetic(), None, content);
    let carol = f.account("Carol");
    // The frame of `frames` that tells of fuel.
    let fuel_frame = |frames: Vec<Vec<RawMessage>>| {
        let mut told = frames
            .into_iter()
            .filter(|frame| !fuel_told(frame).is_empty());
        told.next().expect("a frame tells of fuel")
    };
    // The 0x1CC delta after the one `OnFuelChanged` of that frame, which tells `change` of type 2.
    let told = |reader: &mut OutboxReader, change: (f32, f32)| -> Vec<u8> {
        let frame = fuel_frame(drain_frames(reader));
        assert_eq!(
            fuel_told(&frame),
            [(41, (2, change.0, change.1), Some(230))]
        );
        let event = frame
            .iter()
            .position(|m| !fuel_told(slice::from_ref(m)).is_empty());
        let [body] = &deltas(&frame[event.unwrap()..], 41, 0x1CC)[..] else {
            panic!("no pool entry after the event");
        };
        body.clone()
    };

    // Four gains, the last at the maximum, then a spend of one, each to both. The entry opens
    // with `ae01 ce01`, f1's second map, and is the captures' 25 bytes with its amount or 20 with
    // its time alone (their shuriken entries).
    let mut at = Instant::now();
    let changes = [(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 3.0), (3.0, 2.0)];
    for (counter, (old, new)) in (1..).zip(changes) {
        let (item, path) = [(gain_item, &gain), (loss_item, &loss)][usize::from(counter > 4)];
        at += Duration::from_millis(100);
        push(&f, begin(item, counter, path), at);
        let path = path.clone();
        push(
            &f,
            libretrv_world::abilities::AbilityInput::End {
                counter,
                path,
                until: None,
            },
            at,
        );
        f.host.drain_inbox(&mut f.store, SessionId(1));
        for reader in [&mut to_alice, &mut to_bob] {
            let body = told(reader, (old, new));
            assert_eq!(body[..4], [0xae, 0x01, 0xce, 0x01]);
            assert_eq!(
                body.len(),
                [25, 20][usize::from(old == new)],
                "{old} to {new}"
            );
        }
    }

    // Carol, who comes now, is shown Alice's pool at 2 in her spawn.
    let (mut to_carol, direct) = f.join(3, carol, 43);
    let shown = direct
        .iter()
        .filter(|m| m.type_id == wire::WorldPlayerFullData::TYPE_ID);
    let blob = shown
        .map(shown_blob)
        .find(|blob| EntityView::parse(blob).unwrap().id() == 41);
    let alice_shown = EntityView::parse(blob.as_deref().unwrap()).unwrap();
    let Some(Val::Obj(pools)) = alice_shown.component(0x1CC).unwrap().field(1) else {
        panic!("no pools");
    };
    let Some(Val::Map(held)) = pools.get(0, 1) else {
        panic!("{pools:?}");
    };
    let [(2, Val::Obj(pool))] = &held[..] else {
        panic!("{held:?}");
    };
    assert_eq!(pool.get(0, 0), Some(&Val::F32(2.0)));
    assert!(matches!(pool.get(0, 1), Some(Val::F64(_))));
    drain(&mut to_carol);

    // Ten seconds after its last change it goes back to 0, for everyone.
    f.host
        .think(&mut f.store, at + Duration::from_millis(9_900));
    assert!(fuel_told(&drain(&mut to_bob)).is_empty());
    f.host
        .think(&mut f.store, at + Duration::from_millis(10_050));
    for reader in [&mut to_alice, &mut to_bob, &mut to_carol] {
        told(reader, (2.0, 0.0));
    }

    // A class switch tells, at 0, each type whose definition's f4 holds 1, then their entries
    // patched in place (op 2), each an empty object, in one frame. The official switch frames
    // do the same.
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let frame = fuel_frame(drain_frames(&mut to_bob));
    let switch = [(1, 0.0, 0.0), (2, 0.0, 0.0)].map(|change| (41, change, Some(230)));
    assert_eq!(fuel_told(&frame), switch);
    let entries = [
        0xae, 0x01, 0xce, 0x01, 0xae, 0x02, 0x14, 0x1e, 0x24, 0x1e, 0x08, 0x1e, 0x1e,
    ];
    assert_eq!(deltas(&frame, 41, 0x1CC), [entries.to_vec()]);
    // A switch tells the reset of a type whose definition's f4 holds 1, drops a pool of the f1 map
    // without it silently, and leaves the f0 map's.
    // A new player's first two bar items cast a 0x20C {4, +3} and one {3, +1}.
    let bar = new_bar();
    let fuel = |path, kind, amount| {
        let fuel = EffectDetail::Fuel { kind, amount };
        effect_prefab(path, vec![FUEL_CHANGE_COMPONENT], f32::MIN, fuel)
    };
    let cast = |(path, _): &(String, u64), effect| free_cast(path, None, &[effect]);
    let mut content = (*tables::placeholder()).clone();
    let added = [fuel("zq/upgrade", 4, 3.0), fuel("zq/flask", 3, 1.0)];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    let uses = [cast(&bar[0], "zq/upgrade"), cast(&bar[1], "zq/flask")];
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    // Made-up definitions as the install's dragonpower, flask and upgrade.
    let def = |flags| FuelDef {
        max: 1e5,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags,
    };
    content.fuels = FuelDefs::from_defs([(1, def(vec![1])), (3, def(vec![2])), (4, def(vec![]))]);
    let (mut f, mut to_alice, mut to_bob, _) = two_players(synthetic(), None, content);
    let at = Instant::now();
    for (counter, (path, item)) in (1..).zip(&bar[..2]) {
        push(&f, begin(*item, counter, path), at);
        let path = path.clone();
        push(
            &f,
            AbilityInput::End {
                counter,
                path,
                until: None,
            },
            at,
        );
    }
    f.host.drain_inbox(&mut f.store, SessionId(1));
    drain(&mut to_alice);
    let filled = [(4, 0.0, 3.0), (3, 0.0, 1.0)].map(|change| (41, change, Some(230)));
    assert_eq!(fuel_told(&drain(&mut to_bob)), filled);

    // Only type 1 is told; f1's map patches key 1 (0 to 0, neither field) and key 4 (f0 0),
    // and f0's map, the flask's, is not in the update.
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let entries = [
        0xae, 0x01, 0xce, 0x01, 0xae, 0x02, 0x14, 0x1e, 0x44, 0x04, 0, 0, 0, 0, 0x1e, 0x08, 0x1e,
        0x1e,
    ];
    for reader in [&mut to_alice, &mut to_bob] {
        let frames = drain_frames(reader);
        let mut told = frames.iter().filter(|frame| !fuel_told(frame).is_empty());
        let frame = told.next().expect("a frame tells of fuel");
        assert_eq!(fuel_told(frame), [(41, (1, 0.0, 0.0), Some(230))]);
        assert_eq!(deltas(frame, 41, 0x1CC), [entries.to_vec()]);
        assert!(told.next().is_none());
    }
}
