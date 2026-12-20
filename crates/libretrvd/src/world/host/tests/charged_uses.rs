//! Charged shots and throws, no-ride, blast leaps and held channels.

use super::*;

/// A charged shot fires the tier its hold reached, once, and ends its use there.
#[test]
fn charged_shot_fires_once() {
    use libretrv_content::tables::{
        AbilityUse, CHARGED_USE, ChargeTier, Charged, Prefab, UseKind, prefab_key,
    };
    use libretrv_entity::{UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const PICK: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/charge_shot";
    let bullets = ["abilities/zq/a", "abilities/zq/b", "abilities/zq/c"];
    let tier = |percent, at: usize, speed| ChargeTier {
        percent,
        bullet: prefab_key(bullets[at]),
        speed,
        energy: 40.0,
    };
    let tiers = [
        tier(0.0, 0, 20.0),
        tier(40.0, 1, 35.0),
        tier(100.0, 2, 150.0),
    ];
    let charged = Charged {
        tiers: (0..).zip(tiers).collect(),
        full: 1.0,
        cast_modifiers: vec![slow(0.6)],
        pierces_bodies: false,
        pierces_terrain: false,
        meets_bodies: true,
        cooldown: 0.0,
        cooldown_vfx: String::new(),
        cooldown_sound: String::new(),
    };
    let more = vec![
        bare_pick(PICK, 1, 19),
        AbilityUse {
            path: prefab_key(SHOT),
            components: vec![CHARGED_USE],
            slot_type: Some(19),
            kind: UseKind::Charged(charged),
            ..AbilityUse::default()
        },
    ];
    let prefabs = bullets.map(|path| Prefab {
        path: prefab_key(path),
        ..wearing_bullet()
    });
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs.to_vec());
    let mut client = PickerClient::new(&f);
    let (picker, shot) = (bar_id(&f, PICK), bar_id(&f, SHOT));
    // The charged bullets Alice is told of, each's prefab, draw and velocity, and her energy.
    let fired = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns =
            spawns.filter(|spawn| bullets.map(Some).contains(&spawn.asset_path.as_deref()));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let velocity = view.component(TRANSFORM).unwrap().field(1);
            (spawn.asset_path.unwrap(), spawn.unknown_7, velocity)
        });
        fired.collect::<Vec<_>>()
    };
    let energy = |told: &[RawMessage]| {
        (-75..=100).find(|e| told.contains(&protocol::set_combat_energy_local(41, *e)))
    };
    let mut draws = Prediction::new(41);
    let mut next = |path: &str, speed: f32| {
        let velocity = Some(Val::Floats(vec![speed, 0.0, 0.0]));
        (path.to_owned(), Some(draws.next_u64() as i64), velocity)
    };
    let begin = |f: &mut Fixture, client: &mut PickerClient, counter| {
        client.begin(f, picker, counter, PICK);
        client.verify(f, picker, counter, 19);
    };
    let ms = Duration::from_millis;
    // A at 0.2 s: the next draw, 40 spent, and the end told to Bob at the shot, the slow off.
    begin(&mut f, &mut client, 1);
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, picker as i64)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1);
    drain(&mut to_alice);
    client.late = ms(200);
    client.charge(&mut f, shot, 1);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&told), [next(bullets[0], 20.0)]);
    assert_eq!(energy(&told), Some(60));
    assert!(seen.contains(&protocol::end_interaction(41)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1);
    client.end(&mut f, 1);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    // An End with no shot fires and spends nothing.
    begin(&mut f, &mut client, 2);
    client.end(&mut f, 2);
    let told = drain(&mut to_alice);
    assert!(fired(&told).is_empty() && energy(&told).is_none());
    // B at 0.5 s and C at 1.2 s, each's repeat drawing and firing nothing.
    for (counter, start, hold, at) in [(3, 1000, 500, 1), (4, 2000, 1200, 2)] {
        client.late = ms(start);
        begin(&mut f, &mut client, counter);
        client.late += ms(hold);
        client.charge(&mut f, shot, counter);
        client.charge(&mut f, shot, counter);
        client.end(&mut f, counter);
        let speed = [20.0, 35.0, 150.0][at];
        assert_eq!(fired(&drain(&mut to_alice)), [next(bullets[at], speed)]);
    }
    // Shots at one instant spend it below 1, and the next begin waits for its deadline and is
    // cancelled to Alice.
    client.late = ms(60_000);
    for counter in 5..=7 {
        begin(&mut f, &mut client, counter);
        client.charge(&mut f, shot, counter);
        client.end(&mut f, counter);
        let fired = fired(&drain(&mut to_alice));
        if counter == 5 {
            assert_eq!(fired, [next(bullets[0], 20.0)]);
        }
    }
    begin(&mut f, &mut client, 8);
    drain(&mut to_bob);
    f.host
        .think(&mut f.store, client.base + client.late + ms(300));
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 8)));
    assert!(!drain(&mut to_bob).contains(&protocol::cancel_interaction(41, 8)));
    // Unarmed, its energy back, the begin is cancelled to Alice at once.
    client.late = ms(120_000);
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
    begin(&mut f, &mut client, 9);
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 9)));
}

/// A no-ride ends the ride once, refuses rides, and clears at the off press and at death.
#[test]
fn no_ride_ends_and_refuses() {
    use libretrv_content::tables::{
        AbilityUse, ApplyEffects, EffectDetail, NO_RIDE_COMPONENT, SelfCast, UseKind, prefab_key,
    };
    use libretrv_entity::{ComponentView, Val};
    const FORM: &str = "abilities/zq/form";
    const HOLD: &str = "abilities/zq/form_hold";
    const NO_RIDE: &str = "abilities/zq/form_no_ride";
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let hold = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(NO_RIDE)],
        held: true,
        ends_children: true,
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(HOLD, 0x5C, 12.0, hold),
        effect(NO_RIDE, NO_RIDE_COMPONENT, -1.0, EffectDetail::Other),
    ];
    let mut form = engine_cast(FORM);
    if let UseKind::SelfCast(cast) = &mut form.kind {
        *cast = SelfCast {
            effects: vec![prefab_key(HOLD)],
            cost: 0,
            toggle: true,
            toggle_wait: 2.0,
            ..cast.clone()
        };
    }
    let more = vec![AbilityUse {
        slot_type: Some(3),
        ..form
    }];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let mut client = PickerClient::new(&f);
    let item = bar_id(&f, FORM);
    let ms = Duration::from_millis;
    // f6 as its four indices rising, each set to `reason`, then the terminator.
    let f6 = |reason: u8| {
        let mut body = vec![0xBE, 0x06, 0x40];
        body.extend([0x04, 0x14, 0x24, 0x34].iter().flat_map(|i| [*i, reason]));
        body.extend([0x08, 0x1E]);
        vec![(protocol::CONVEYANCE_COMPONENT, body)]
    };
    let blocks = |told: &[RawMessage]| -> Vec<Vec<(u64, Vec<u8>)>> {
        let updates = told
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let wires = updates.map(update_components);
        wires
            .filter(|on| on.iter().any(|(wire, _)| *wire == 0xA2))
            .collect()
    };
    let rode = |told: &[RawMessage]| {
        let (added, _) = f1_patches(told, 41);
        let own = added.iter().flat_map(|(_, _, overrides)| overrides);
        let own = own.filter(|(wire, _)| *wire == NO_RIDE_COMPONENT);
        let s1_f0 = |(wire, body): &(u64, Vec<u8>)| {
            ComponentView::parse_delta(*wire, body).unwrap().get(1, 0)
        };
        own.map(s1_f0).collect::<Vec<_>>()
    };
    let press = |f: &mut Fixture, client: &mut PickerClient, counter, at| {
        f.host.think(&mut f.store, client.base + ms(at));
        client.late = ms(at);
        client.begin(f, item, counter, FORM);
        let end = [Param::Int64(counter), Param::text(Vec::new())];
        client.answer(f, net_event::END_OR_QUEUE_INTERACTION, &end)
    };
    let mount = |state| [Param::Uint(state), Param::Int(12)];
    let on_foot = protocol::conveyance_update(41, protocol::ON_FOOT, None, 0);
    // Her own client is told the hide mask alone (`ride_on`).
    let alone = vec![vec![protocol::hide_mask_update(41, 0)]];
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    drain(&mut to_bob);
    f.host.think(&mut f.store, client.base + ms(100));
    client.late = ms(100);
    client.begin(&mut f, item, 1, FORM);
    let told = drain(&mut to_alice);
    assert_eq!(blocks(&told), [f6(0x04)], "f6 [2, 2, 2, 2] to her alone");
    assert_eq!(rode(&told), [Some(Val::Bool(true))]);
    let theirs = drain(&mut to_bob);
    assert_eq!((blocks(&theirs).len(), rode(&theirs)), (0, vec![None]));
    // Her next event, a Ping out of its layout, ends the ride, told to both once. Her own
    // dismount then, a mount and a glide find her on foot, told to her alone. The mount's
    // weapon hide stays cleared, told to her alone.
    let ended = client.answer(&mut f, net_event::PING, &[]);
    let relayed = ended.others.iter().flat_map(|(frame, _)| frame);
    assert_eq!(relayed.filter(|told| **told == on_foot).count(), 1);
    assert_eq!(ended.own, alone);
    client.late = ms(200);
    for (event, params) in [
        (net_event::SET_CLIENT_MOUNTED, &mount(0)[..]),
        (net_event::SET_CLIENT_MOUNTED, &mount(1)),
        (net_event::ENABLE_WINGS_MOVEMENT, &[]),
    ] {
        let answer = client.answer(&mut f, event, params);
        assert_eq!((&answer.own, answer.others.len()), (&alone, 0), "{event}");
    }
    let hide = [Param::Int(0), Param::Uint(2), Param::Int(1)];
    let hidden = client.answer(&mut f, net_event::HIDE_EQUIPMENT_SLOT, &hide);
    let cleared = vec![vec![protocol::hide_mask_update(41, 0)]];
    assert_eq!((hidden.own, hidden.others.len()), (cleared, 0));
    let end = [Param::Int64(1), Param::text(Vec::new())];
    client.act(&mut f, net_event::END_OR_QUEUE_INTERACTION, &end);
    // The off press at 2.5 s frees her: f6 four 0s, and her mount rides.
    press(&mut f, &mut client, 2, 2500);
    assert_eq!(blocks(&drain(&mut to_alice)), [f6(0x00)]);
    let rides = client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    assert_eq!(rides.others.len(), 1);
    // On foot, pressed again at 3 s: no s1 f0; her death ends it.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    press(&mut f, &mut client, 3, 3000);
    let told = drain(&mut to_alice);
    assert_eq!((blocks(&told), rode(&told)), (vec![f6(0x04)], vec![None]));
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    f.moved(2, [f.spawn[0] + 2.0, f.spawn[1], f.spawn[2]]);
    let (mut at, mut died) = (client.base + ms(3000), false);
    for _ in 0..50 {
        at += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, at);
        f.host.think(&mut f.store, at);
        let told = drain(&mut to_alice);
        died |= names(&told).contains(&"OnPlayerDeath".to_owned());
        if !blocks(&told).is_empty() {
            assert_eq!((died, blocks(&told)), (true, vec![f6(0x00)]));
            return;
        }
    }
    panic!("f6 not cleared at her death");
}

/// A charged throw or shot fires the tier its hold reached.
#[test]
fn charge_fires_reached_tier() {
    use libretrv_content::tables::{
        AbilityUse, CHARGED_THROW_USE, CHARGED_USE, ChargeTier, Charged, EffectDetail, Prefab,
        SLOT_SWAP_COMPONENT, SlotSwap, THROWER_USE, ThrowCharge, ThrowTier, Thrower, UseKind,
        prefab_key,
    };
    use libretrv_entity::{ComponentView, UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const SNARE: &str = "abilities/zq/snare";
    const LOB: &str = "abilities/zq/lob";
    // A, B and C, the tiers' speed, gravity and energy, then D, the 0x72's.
    let nets = ["a", "b", "c", "d"].map(|net| prefab_key(&format!("abilities/zq/net_{net}")));
    let throws = [
        (8.0, -15.0, 0.0),
        (12.0, -20.0, 0.0),
        (16.0, -25.0, 30.0),
        (12.0, -10.0, 0.0),
    ];
    let tier = |at: usize, percent| ThrowTier {
        percent,
        projectile: nets[at].clone(),
        speed: throws[at].0,
        gravity: throws[at].1,
        energy: throws[at].2,
    };
    let charge = ThrowCharge {
        tiers: [(0, tier(0, 0.0)), (1, tier(1, 50.0)), (2, tier(2, 100.0))].into(),
        full: 1.5,
    };
    let thrower = |path: &str, slot_type, kind, charge| AbilityUse {
        path: prefab_key(path),
        components: vec![kind],
        slot_type: Some(slot_type),
        kind: UseKind::Thrower(Thrower {
            bullet: nets[3].clone(),
            speed: 12.0,
            gravity: -10.0,
            consumes: false,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 4.0,
            fuel: 0.0,
            field_22: false,
            masks: [vec![1], Vec::new()],
            charges: 1,
            charge,
        }),
        ..AbilityUse::default()
    };
    let more = vec![
        thrower(SNARE, 1, CHARGED_THROW_USE, Some(charge)),
        thrower(LOB, 2, THROWER_USE, None),
    ];
    let prefabs = nets.clone().map(|path| Prefab {
        path,
        ..wearing_bullet()
    });
    let (mut f, mut to_alice, _) = bare_picker_kit(more, prefabs.to_vec());
    let mut client = PickerClient::new(&f);
    let (snare, lob) = (bar_id(&f, SNARE), bar_id(&f, LOB));
    // The nets Alice is told of, each's prefab, draw, speed and gravity, and her energy.
    let thrown = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| {
            nets.iter()
                .any(|net| spawn.asset_path.as_ref() == Some(net))
        });
        let thrown = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            let (Some(Val::Floats(velocity)), Some(Val::F32(gravity))) =
                (transform.field(1), transform.field(3))
            else {
                panic!("no velocity or gravity");
            };
            let speed = velocity.iter().map(|k| k * k).sum::<f32>().sqrt().round();
            (spawn.asset_path.unwrap(), spawn.unknown_7, speed, gravity)
        });
        thrown.collect::<Vec<_>>()
    };
    let energy = |told: &[RawMessage]| {
        (0..=100).find(|e| told.contains(&protocol::set_combat_energy_local(41, *e)))
    };
    let mut draws = Prediction::new(41);
    let (ms, aim) = (Duration::from_millis, [Param::Vec3f([1.0, 0.0, 0.0])]);
    // Each a begin after a think, which runs the cooldowns as the world's ticks do, then its RPC
    // and End in their order.
    let cases = [
        (1, snare, 0, 200, 200, 380, 0),
        (3, snare, 5000, 6000, 6000, 380, 1),
        (4, snare, 10_000, 12_000, 12_000, 380, 2),
        (5, snare, 20_000, 20_500, 22_000, 380, 0),
        (6, lob, 30_000, 30_000, 30_000, 57, 3),
    ];
    for (counter, item, begin, end, rpc, on, at) in cases {
        client.late = ms(begin);
        f.host.think(&mut f.store, client.base + client.late);
        let path = if item == lob { LOB } else { SNARE };
        client.begin(&mut f, item, counter, path);
        client.late = ms(end.min(rpc));
        if end < rpc {
            client.end(&mut f, counter);
            client.late = ms(rpc);
        }
        client.rpc(&mut f, "SetAimDirectionAndFire", on, item, counter, &aim);
        if end >= rpc {
            client.end(&mut f, counter);
        }
        let told = drain(&mut to_alice);
        let (speed, gravity, spent) = throws[at];
        let draw = Some(draws.next_u64() as i64);
        assert_eq!(thrown(&told), [(nets[at].clone(), draw, speed, gravity)]);
        assert_eq!(energy(&told), (spent > 0.0).then_some(70), "{counter}");
        if counter == 1 {
            // Its cooldown told, and a begin within it cancelled at its deadline.
            assert_eq!(cooldowns_started(&told, 41), [(prefab_key(SNARE), 4.0)]);
            client.late = ms(1000);
            client.begin(&mut f, snare, 2, SNARE);
            f.host.think(&mut f.store, client.base + ms(1300));
            assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 2)));
        }
    }
    // A worn trigger's slot swap over a charging shot releases it, and the free charge the swap
    // lays fires the full tier, spending nothing.
    const PICK: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/charge_shot";
    const FREE: &str = "abilities/zq/full_charge";
    const LUCKY: &str = "abilities/zq/lucky";
    const PROC: &str = "abilities/zq/lucky_proc";
    const GLOW: &str = "abilities/zq/lucky_glow";
    let bullets = ["abilities/zq/a", "abilities/zq/c"];
    let charged = |full, energy| {
        let tier = |percent, at: usize, speed| ChargeTier {
            percent,
            bullet: prefab_key(bullets[at]),
            speed,
            energy,
        };
        let tiers = [tier(0.0, 0, 20.0), tier(100.0, 1, 150.0)];
        UseKind::Charged(Charged {
            tiers: (0..).zip(tiers).collect(),
            full,
            cast_modifiers: Vec::new(),
            pierces_bodies: false,
            pierces_terrain: false,
            meets_bodies: true,
            cooldown: 0.0,
            cooldown_vfx: String::new(),
            cooldown_sound: String::new(),
        })
    };
    let item = |path: &str, slot, component, kind| AbilityUse {
        path: prefab_key(path),
        components: vec![component],
        slot_type: Some(slot),
        kind,
        ..AbilityUse::default()
    };
    let more = vec![
        bare_pick(PICK, 1, 19),
        item(SHOT, 19, CHARGED_USE, charged(1.0, 40.0)),
        item(FREE, 23, CHARGED_USE, charged(0.0, 0.0)),
        AbilityUse {
            slot_type: Some(15),
            ..wearing(LUCKY, &[PROC])
        },
    ];
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let proc = EffectDetail::Trigger(trigger(GLOW, 19, 5.0));
    let glow = EffectDetail::SlotSwap(SlotSwap {
        plays: 23,
        picker: 1,
        ends_at_begin: true,
        ends_mid_use: false,
    });
    let mut prefabs = vec![
        effect(PROC, 0x12C, -1.0, proc),
        effect(GLOW, SLOT_SWAP_COMPONENT, 5.0, glow),
    ];
    prefabs.extend(bullets.map(|path| Prefab {
        path: prefab_key(path),
        ..wearing_bullet()
    }));
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let mut client = PickerClient::new(&f);
    let (picker, shot, free) = (bar_id(&f, PICK), bar_id(&f, SHOT), bar_id(&f, FREE));
    // The charged bullets Alice is told of, each's prefab, draw and velocity, and her energy.
    let fired = |told: &[RawMessage]| -> Vec<_> {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns =
            spawns.filter(|spawn| bullets.map(Some).contains(&spawn.asset_path.as_deref()));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let velocity = view.component(TRANSFORM).unwrap().field(1);
            (spawn.asset_path.unwrap(), spawn.unknown_7, velocity)
        });
        fired.collect()
    };
    let energy = |told: &[RawMessage]| {
        (-75..=100).find(|e| told.contains(&protocol::set_combat_energy_local(41, *e)))
    };
    let mut draws = Prediction::new(41);
    let mut next = |at: usize, speed: f32| {
        let velocity = Some(Val::Floats(vec![speed, 0.0, 0.0]));
        let draw = Some(draws.next_u64() as i64);
        (bullets[at].to_owned(), draw, velocity)
    };
    // The ids `messages` remove from Alice's effect map f0, where a trigger's swap goes.
    let gone = |messages: &[RawMessage]| -> Vec<u64> {
        let bodies = deltas(messages, 41, 0x102).into_iter();
        let patches = bodies.filter_map(|body| {
            let view = ComponentView::parse_delta(0x102, &body).unwrap();
            view.patch(0, 0)
        });
        patches.flat_map(|patch| patch.removed).collect()
    };
    let plays = |slot: u8| vec![vec![(0x144, vec![0x1e, 0x00, slot * 2, 0x1e])]];
    let (ms, ended) = (Duration::from_millis, protocol::end_interaction(41));
    // The charge's begin puts the swap on at the next tick, which cancels nothing.
    client.begin(&mut f, picker, 1, PICK);
    client.verify(&mut f, picker, 1, 19);
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.think(&mut f.store, client.base + ms(40));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let cancel = protocol::cancel_interaction(41, 1);
    assert_eq!(bar_patches(&told), plays(23));
    assert!(!told.contains(&cancel) && !seen.contains(&cancel));
    // Its shot with no End fires A and spends 40, and Bob is told the use ended.
    client.late = ms(200);
    client.charge(&mut f, shot, 1);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&told), [next(0, 20.0)]);
    assert!(energy(&told) == Some(60) && seen.contains(&ended));
    // The free charge gives the picker back; the swap goes at the next tick, told to both.
    client.begin(&mut f, picker, 2, PICK);
    client.verify(&mut f, picker, 2, 23);
    assert_eq!(bar_patches(&drain(&mut to_alice)), plays(19));
    drain(&mut to_bob);
    f.host.think(&mut f.store, client.base + ms(240));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(gone(&told).len() == 1 && gone(&seen).len() == 1);
    // Its shot fires C and spends nothing, and Bob is told the use ended.
    client.late = ms(280);
    client.charge(&mut f, free, 2);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&told), [next(1, 150.0)]);
    assert!(energy(&told).is_none() && seen.contains(&ended));
    // Past the trigger's cooldown, a second swap left unused goes at 5 s, the picker back.
    f.host.think(&mut f.store, client.base + ms(5_960));
    client.late = ms(6_000);
    client.begin(&mut f, picker, 3, PICK);
    client.verify(&mut f, picker, 3, 19);
    f.host.think(&mut f.store, client.base + ms(6_040));
    assert_eq!(bar_patches(&drain(&mut to_alice)), plays(23));
    client.late = ms(6_200);
    client.charge(&mut f, shot, 3);
    assert_eq!(fired(&drain(&mut to_alice)), [next(0, 20.0)]);
    for (at, removed, patched) in [(10_900, 0, vec![]), (11_100, 1, plays(19))] {
        f.host.think(&mut f.store, client.base + ms(at));
        let told = drain(&mut to_alice);
        assert_eq!((gone(&told).len(), bar_patches(&told)), (removed, patched));
    }
}

/// A blast leap pays at its begin and blasts the ground below once, before anything after it.
#[test]
fn blast_leap_pays_on_begin() {
    use libretrv_content::tables::{
        AbilityUse, BLAST_LEAP_USE, BlastLeap, DamageInfo, EffectDetail, Explosion, MeleeShape,
        Prefab, SLOW_FALL_COMPONENT, UseKind, prefab_key,
    };
    use libretrv_entity::wires::{PREDICTED, TEAM, TRANSFORM};
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::abilities::Prediction;
    const LEAP: &str = "abilities/zq/leap";
    const BLAST: &str = "abilities/zq/leap_blast";
    const FALL: &str = "abilities/zq/leap_fall";
    const GUN: &str = "abilities/zq/gun";
    let leap = AbilityUse {
        path: prefab_key(LEAP),
        components: vec![BLAST_LEAP_USE],
        slot_type: Some(2),
        kind: UseKind::BlastLeap(BlastLeap {
            explosion: prefab_key(BLAST),
            delay: 0.5,
            cost: 65,
            cast_modifiers: vec![slow(0.5)],
            effects: vec![prefab_key(FALL)],
            ..BlastLeap::default()
        }),
        ..AbilityUse::default()
    };
    let gun = AbilityUse {
        slot_type: Some(19),
        ..engine_shooter(GUN)
    };
    let hit = DamageInfo {
        flat: 10,
        damage_type: 0,
        factor: 6.0,
        ..DamageInfo::DEFAULT
    };
    let explosion = Explosion {
        hit: hit_of(hit),
        shape: Some(MeleeShape::Sphere { radius: 4.0 }),
        offset: [0.0; 3],
        max_targets: 100,
        removes: true,
    };
    let prefabs = vec![
        Prefab {
            path: prefab_key(BLAST),
            components: vec![0x2E, 0xB2],
            explosion: Some(Box::new(explosion)),
            ..Prefab::default()
        },
        effect_prefab(FALL, vec![SLOW_FALL_COMPONENT], 3.25, EffectDetail::Other),
        wearing_bullet(),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![leap, gun], prefabs);
    let mut client = PickerClient::new(&f);
    let (leap, gun, sword) = (bar_id(&f, LEAP), bar_id(&f, GUN), bar_id(&f, BARE_SWORD));
    // Alice 3 blocks above the ground beside a mob, Bob out of the explosions' reach.
    let alice = f.host.members[&SessionId(1)].account;
    let (mob, at) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    let ground = f.spawn[1];
    let above = |up: f32| [at[0] + 1.0, ground + up, at[2]];
    f.moved(1, above(3.0));
    f.moved(2, [at[0] + 11.0, ground + 3.0, at[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // What Alice is told spawns of `path`: each's owner, draw and place. The explosion does not
    // fly: 0x2E f0, 0x0C and 0x28 alone.
    let spawned = |told: &[RawMessage], path: &str| -> Vec<_> {
        let path = prefab_key(path);
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&path));
        let spawns = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            if path == prefab_key(BLAST) {
                let form = (view.wires().collect::<Vec<_>>(), transform.fields(0));
                assert_eq!(form, (vec![TRANSFORM, TEAM, PREDICTED], vec![0]));
            }
            (spawn.owner_entity_id, spawn.unknown_7, transform.field(0))
        });
        spawns.collect()
    };
    let mut draws = Prediction::new(41);
    let mut next = || Some(draws.next_u64() as i64);
    let landing = Some(Val::Floats(above(0.0).to_vec()));
    let (ms, base) = (Duration::from_millis, client.base);
    // 65 and the slow fall at the begin, the slow off at the End, the blast past 0.5 s.
    client.begin(&mut f, leap, 1, LEAP);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(told.contains(&protocol::set_combat_energy_local(41, 35)));
    let (fell, _) = f1_patches(&seen, 41);
    assert!(fell.len() == 1 && fell[0].1 == prefab_key(FALL));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1);
    client.late = ms(50);
    client.end(&mut f, 1);
    assert_eq!(deltas(&drain(&mut to_bob), 41, 0x0E).len(), 1);
    f.host.think(&mut f.store, base + ms(480));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    f.host.think(&mut f.store, base + ms(520));
    let blast = (Some(41), next(), landing.clone());
    assert_eq!(spawned(&drain(&mut to_alice), BLAST), [blast]);
    f.host.think(&mut f.store, base + ms(560));
    let told = drain(&mut to_alice);
    assert!(told.iter().filter_map(set_health).any(|(id, _)| id == mob));
    // A shooter's begin past 0.5 s, before a tick: the blast first, then its shot's draw.
    client.late = ms(60_000);
    client.begin(&mut f, leap, 2, LEAP);
    client.late += ms(510);
    client.begin(&mut f, gun, 3, GUN);
    let blast = (Some(41), next(), landing.clone());
    assert_eq!(spawned(&drain(&mut to_alice), BLAST), [blast]);
    client.shoot(&mut f, gun, 3);
    let bullet = &spawned(&drain(&mut to_alice), "abilities/zq/wearing_bullet")[0];
    assert_eq!(bullet.1, next());
    // An Other at 0.2 s sets the blast off at once, and the tick past 0.5 s adds none.
    client.late = ms(120_000);
    client.begin(&mut f, leap, 4, LEAP);
    client.late += ms(200);
    client.begin(&mut f, sword, 5, BARE_SWORD);
    let blast = (Some(41), next(), landing);
    assert_eq!(spawned(&drain(&mut to_alice), BLAST), [blast]);
    f.host.think(&mut f.store, base + ms(120_600));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    // Bob's strikes kill Alice at 0.2 s, the two before it a hit window apart: no blast; then she
    // lives again.
    let began = protocol::begin_interaction(41, leap as i64);
    let strike = |f: &mut Fixture, at| {
        let at = base + ms(at);
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, at);
    };
    f.moved(2, above(3.5));
    strike(&mut f, 179_600);
    strike(&mut f, 179_900);
    client.late = ms(180_000);
    drain(&mut to_bob);
    client.begin(&mut f, leap, 6, LEAP);
    assert!(drain(&mut to_bob).contains(&began));
    strike(&mut f, 180_200);
    f.host.think(&mut f.store, base + ms(180_600));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    let gate = base + ms(180_600) + tuning().combat.respawn_delay;
    f.host.think(&mut f.store, gate);
    f.host.respawn(SessionId(1));
    // 60 blocks up, no ground: no blast. Neither drew: the next shot takes the next draw.
    f.moved(1, above(60.0));
    client.late = gate - base + ms(1_000);
    drain(&mut to_bob);
    client.begin(&mut f, leap, 7, LEAP);
    assert!(drain(&mut to_bob).contains(&began));
    f.host.think(&mut f.store, base + client.late + ms(600));
    assert!(spawned(&drain(&mut to_alice), BLAST).is_empty());
    client.late += ms(1_000);
    client.begin(&mut f, gun, 8, GUN);
    client.shoot(&mut f, gun, 8);
    let bullet = &spawned(&drain(&mut to_alice), "abilities/zq/wearing_bullet")[0];
    assert_eq!(bullet.1, next());
}

/// A held channel ticks from its start event until its end and hits what its shape covers.
#[test]
fn held_channel_ticks_until_end() {
    use libretrv_content::tables::{ClassChannels, DamageInfo, FuelDef, FuelDefs, FuelMode};
    const PICK: &str = "abilities/zq/flame_pick";
    const FLAME: &str = "abilities/zq/flame";
    let hit = DamageInfo {
        flat: 10,
        damage_type: 0,
        power: Some(200),
        block_damage: 1,
        fuel_type: 1,
        fuel_amount: 1.0,
        ..DamageInfo::DEFAULT
    };
    let (flame, path) = zq_channel(FLAME, vec![slow(0.6)], hit_of(hit), "zq");
    let more = vec![bare_pick(PICK, 1, 19), flame];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, Vec::new(), |c| {
        c.channels = ClassChannels::from_iter([((FLAME.to_owned(), "zq.gsf".to_owned()), path)])
            .with_set("bard", "zq.gsf");
        // The mobs stand their first quarter second, which the landings' timing below holds.
        let data = (*c.data).clone().with_mob_wake(Duration::from_millis(250));
        c.data = Arc::new(data);
        let dragonpower = FuelDef {
            max: 6.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        c.fuels = FuelDefs::from_defs([(1, dragonpower)]);
    });
    let mut client = PickerClient::new(&f);
    let picker = bar_id(&f, PICK);
    // Alice facing +x between a mob 3 behind and one 3 ahead, Bob 11 aside.
    let alice = f.host.members[&SessionId(1)].account;
    let start = f.spawn;
    let (behind, _) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    let at = [start[0] + 6.0, start[1], start[2]];
    f.moved(1, at);
    let (ahead, _) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    f.moved(2, [at[0], at[1], at[2] + 11.0]);
    f.host.face(SessionId(1), std::f32::consts::FRAC_PI_2);
    drain(&mut to_alice);
    drain(&mut to_bob);
    damaged(&mut f, 1);
    let hits = |told: &[RawMessage], mob: u64| {
        let health = told.iter().filter_map(set_health);
        health.filter(|(id, _)| *id == mob).count()
    };
    let (ms, base) = (Duration::from_millis, client.base);
    client.begin(&mut f, picker, 1, PICK);
    client.verify(&mut f, picker, 1, 19);
    let seen = drain(&mut to_bob);
    assert!(seen.contains(&protocol::begin_interaction(41, picker as i64)));
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1, "the mod on");
    f.host.think(&mut f.store, base + ms(90));
    assert_eq!(
        hits(&drain(&mut to_alice), ahead),
        0,
        "before its start event"
    );
    // The first tick, before the mob behind can walk into the shape.
    f.host.think(&mut f.store, base + ms(110));
    let mut told = drain(&mut to_alice);
    assert_eq!((hits(&told, ahead), hits(&told, behind)), (1, 0));
    for at in [360, 610] {
        f.host.think(&mut f.store, base + ms(at));
        told.extend(drain(&mut to_alice));
    }
    assert_eq!(hits(&told, ahead), 3);
    client.late = ms(1000);
    client.end(&mut f, 1);
    told.extend(drain(&mut to_alice));
    f.host.think(&mut f.store, base + ms(1500));
    told.extend(drain(&mut to_alice));
    // Each landing fills 1, the mob behind's once it walked into the shape too.
    assert_eq!(hits(&told, ahead), 4);
    let landed = (hits(&told, ahead) + hits(&told, behind)) as f32;
    let mut worn: BTreeMap<[i32; 3], usize> = BTreeMap::new();
    for (pos, ..) in damaged(&mut f, 1) {
        *worn.entry(pos).or_default() += 1;
    }
    // The ground under the shape, each cell once a tick, the one under the mob ahead among them.
    let under = [at[0] as i32 + 3, at[1] as i32 - 1, at[2] as i32];
    assert!(worn.contains_key(&under) && worn.values().all(|&times| times == 4));
    let seen = drain(&mut to_bob);
    assert_eq!(deltas(&seen, 41, 0x0E).len(), 1, "the mod off");
    let ends = seen.iter().filter(|m| **m == protocol::end_interaction(41));
    assert_eq!(ends.count(), 1);
    let pool = fuel_told(&seen)
        .last()
        .map(|&(holder, (kind, _, new), _)| (holder, kind, new));
    assert_eq!(pool, Some((41, 1, landed.min(6.0))));
    // A class switch after the next's first tick ends it: the mod off, no wear after it.
    client.late = ms(5000);
    client.begin(&mut f, picker, 2, PICK);
    client.verify(&mut f, picker, 2, 19);
    f.host.think(&mut f.store, base + ms(5110));
    assert_eq!(damaged(&mut f, 1).len(), worn.len());
    drain(&mut to_bob);
    f.host
        .purchase_class(&mut f.store, SessionId(1), "knight")
        .unwrap();
    assert!(!deltas(&drain(&mut to_bob), 41, 0x0E).is_empty());
    f.host.think(&mut f.store, base + ms(6000));
    assert!(damaged(&mut f, 1).is_empty());
    // Unarmed, in the class again: cancelled to Alice.
    f.host.switch_class(&mut f.store, SessionId(1), 16).unwrap();
    let weapon_slot = 700 + 16 * 6 + 3;
    let unequip = EquipRequest::Unequip;
    f.host
        .equip_request(&mut f.store, SessionId(1), weapon_slot, unequip)
        .unwrap();
    drain(&mut to_alice);
    client.late = ms(60_000);
    client.begin(&mut f, picker, 3, PICK);
    assert!(drain(&mut to_alice).contains(&protocol::cancel_interaction(41, 3)));
}
