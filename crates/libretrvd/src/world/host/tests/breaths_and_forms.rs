//! Swing plans, breaths, multishots, polymorphs and the Dracolyte form.

use super::*;

/// A swing plans every key a 0x278 names, and a base f9 cools its player's path.
#[test]
fn swing_plans_named_keys() {
    use libretrv_content::tables::{
        EffectDetail, NAMED_MODE, PlayAnimation, TAGS_COMPONENT, TextKey, prefab_key,
    };
    const KEYS: &str = "abilities/zq/window_keys";
    const E: &str = "abilities/zq/window_pay";
    const DANCE: &str = "abilities/zq/dance";
    const KEY_CAST: &str = "abilities/zq/window";
    const DANCER: &str = "abilities/zq/dancer";
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let mut pay = effect(E, 0x1D2, 0.5, EffectDetail::Bare);
    pay.components.push(TAGS_COMPONENT);
    (pay.tags, pay.apply_cooldown) = (vec!["silentcooldown".to_owned()], 2.0);
    let key = TextKey {
        key: BARE_KEY.to_owned(),
        effect: prefab_key(E),
    };
    let play = PlayAnimation {
        mode: NAMED_MODE,
        state: "emote_dance".to_owned(),
    };
    let prefabs = vec![
        pay,
        effect(KEYS, 0x278, -1.0, EffectDetail::Keys(vec![key])),
        effect(DANCE, 0x2BA, -1.0, EffectDetail::Animation(play)),
    ];
    let more = vec![
        free_cast(KEY_CAST, Some(1), &[KEYS]),
        free_cast(DANCER, Some(2), &[DANCE]),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    assert!(f.host.registry.content().abilities.engine_ready(DANCER));
    let (alice, mut client) = (SessionId(1), PickerClient::new(&f));
    let t0 = client.base;
    let plan = f.host.swing_plan(alice, BARE_SWORD.as_bytes(), t0).unwrap();
    assert_eq!(plan.variants[0].keys, [(0.3, BARE_KEY.to_owned())]);
    let (window, dancer) = (bar_id(&f, KEY_CAST), bar_id(&f, DANCER));
    client.begin(&mut f, window, 1, KEY_CAST);
    client.end(&mut f, 1);
    drain(&mut to_alice);
    let paid = prefab_key(E);
    let entry = protocol::CooldownEntry {
        path: &paid,
        duration: 2.0,
        vfx: "",
        sound: "",
        remaining: 2.0,
        charges: 0,
        max_charges: 1,
        no_reduction: false,
    };
    let silent = protocol::cooldowns_update(41, &[protocol::CooldownChange::Started(entry)], 1);
    let mut key = |f: &mut Fixture, ms| {
        let at = t0 + Duration::from_millis(ms);
        f.host.think(&mut f.store, at);
        f.host.text_key(&mut f.store, alice, BARE_KEY, at);
        let told = drain(&mut to_alice);
        let (added, _) = map_patches(&told, 41, 0);
        let paid = added.iter().filter(|(_, path, _)| *path == prefab_key(E));
        (paid.count(), told.contains(&silent))
    };
    assert_eq!(key(&mut f, 300), (1, true));
    assert_eq!(key(&mut f, 1_300), (0, false));
    assert_eq!(key(&mut f, 2_400), (1, true));
    // The dance: added, told, and ended at the next tick.
    drain(&mut to_bob);
    client.late = Duration::from_secs(3);
    client.begin(&mut f, dancer, 2, DANCER);
    let (added, _) = f1_changes(&drain(&mut to_bob), 41);
    let danced = added
        .iter()
        .find(|(_, path, ..)| *path == prefab_key(DANCE));
    let (danced, ..) = danced.expect("the dance told");
    f.host
        .think(&mut f.store, t0 + Duration::from_millis(3_100));
    let (_, removed) = f1_changes(&drain(&mut to_bob), 41);
    assert_eq!(removed, [*danced]);
}

/// A breath fires the tier its pool meets at its RPC and ends there.
#[test]
fn breath_fires_tier_pool_meets() {
    use libretrv_content::tables::{
        AbilityUse, BREATH_USE, Breath, BreathTier, EffectDetail, FUEL_CHANGE_COMPONENT, FuelDef,
        FuelDefs, FuelMode, Prefab, UseKind, prefab_key,
    };
    use libretrv_entity::{UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const BREATH: &str = "abilities/zq/breath";
    const CHARGE: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/breath_shot";
    let tier = |need, shot: &str, speed| BreathTier {
        need,
        shot: shot.to_owned(),
        speed,
    };
    let breath = Breath {
        tiers: [(0, tier(0.0, "", 0.0)), (1, tier(3.0, SHOT, 60.0))].into(),
        bone: String::new(),
        health_cost: 0.0,
        fuel_type: 1,
        spend: -1.0,
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(BREATH),
            components: vec![BREATH_USE],
            slot_type: Some(1),
            kind: UseKind::Breath(breath),
            ..AbilityUse::default()
        },
        free_cast(CHARGE, Some(2), &["zq/charge"]),
    ];
    let detail = EffectDetail::Fuel {
        kind: 1,
        amount: 1.0,
    };
    let prefabs = vec![
        effect_prefab("zq/charge", vec![FUEL_CHANGE_COMPONENT], f32::MIN, detail),
        Prefab {
            path: prefab_key(SHOT),
            ..wearing_bullet()
        },
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, |c| {
        let dragonpower = FuelDef {
            max: 6.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        c.fuels = FuelDefs::from_defs([(1, dragonpower)]);
    });
    let mut client = PickerClient::new(&f);
    let (breath, charge) = (bar_id(&f, BREATH), bar_id(&f, CHARGE));
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0], at[1], at[2] - 11.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The breath's bullets Alice is told of: each's draw, place and velocity.
    let fired = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(SHOT));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            let (place, velocity) = (transform.field(0), transform.field(1));
            (spawn.unknown_7, place, velocity)
        });
        fired.collect::<Vec<_>>()
    };
    let fill = |f: &mut Fixture, client: &mut PickerClient, counters: std::ops::Range<i64>| {
        for counter in counters {
            client.begin(f, charge, counter, CHARGE);
            client.end(f, counter);
        }
    };
    let press = |f: &mut Fixture, client: &mut PickerClient, counter, origin| {
        client.begin(f, breath, counter, BREATH);
        let fire = [Param::Vec3f(origin), Param::Vec3f([0.0, 0.0, 1.0])];
        let on = net_event::BREATH_COMPONENT;
        client.rpc(f, "SetProjectileOriginAndFire", on, breath, counter, &fire);
    };
    let mut draws = Prediction::new(41);
    let ms = Duration::from_millis;
    let near = [at[0], at[1] + 1.5, at[2]];
    // Pool 0: nothing fired, spent or drawn, and the end told to Bob at the RPC alone.
    press(&mut f, &mut client, 1, near);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(fired(&told).is_empty() && fuel_told(&told).is_empty());
    assert!(seen.contains(&protocol::begin_interaction(41, breath as i64)));
    assert!(seen.contains(&protocol::end_interaction(41)));
    client.end(&mut f, 1);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    // Pool 4: S along +z at 60 with the first draw, after the reset; its repeat fires nothing.
    fill(&mut f, &mut client, 10..14);
    drain(&mut to_alice);
    client.late = ms(1000);
    press(&mut f, &mut client, 2, near);
    let told = drain(&mut to_alice);
    let first = (
        Some(draws.next_u64() as i64),
        Some(Val::Floats(near.to_vec())),
        Some(Val::Floats(vec![0.0, 0.0, 60.0])),
    );
    assert_eq!(fired(&told), [first]);
    let reset = fuel_told(&told).last().map(|t| (t.0, t.1));
    assert_eq!(reset, Some((41, (1, 4.0, 0.0))));
    let spawn = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).is_ok();
    let changed = |m: &RawMessage| !fuel_told(std::slice::from_ref(m)).is_empty();
    assert!(told.iter().position(changed) < told.iter().position(spawn));
    let fire = [Param::Vec3f(near), Param::Vec3f([0.0, 0.0, 1.0])];
    let on = net_event::BREATH_COMPONENT;
    client.rpc(&mut f, "SetProjectileOriginAndFire", on, breath, 2, &fire);
    client.end(&mut f, 2);
    assert!(fired(&drain(&mut to_alice)).is_empty());
    // Pool 3, sent from 5 blocks off: S leaves from Alice's place.
    fill(&mut f, &mut client, 20..23);
    client.late = ms(2000);
    press(&mut f, &mut client, 3, [at[0] + 5.0, at[1], at[2]]);
    client.end(&mut f, 3);
    let place = fired(&drain(&mut to_alice))
        .pop()
        .and_then(|(_, place, _)| place);
    assert_eq!(place, Some(Val::Floats(at.to_vec())));
    // A Begin and End with no RPC fire nothing, and the use ends.
    drain(&mut to_bob);
    client.late = ms(3000);
    client.begin(&mut f, breath, 4, BREATH);
    client.end(&mut f, 4);
    assert!(fired(&drain(&mut to_alice)).is_empty());
    let seen = drain(&mut to_bob);
    let ends = seen.iter().filter(|m| **m == protocol::end_interaction(41));
    assert_eq!(ends.count(), 1);
    // An RPC ahead of its begin, which the queue drops, takes its draw and spend as it arrives:
    // the next press's S carries the draw after it.
    fill(&mut f, &mut client, 30..33);
    client.late = ms(4000);
    client.rpc(&mut f, "SetProjectileOriginAndFire", on, breath, 5, &fire);
    let spent = fuel_told(&drain(&mut to_alice)).last().map(|t| t.1);
    assert_eq!(spent, Some((1, 3.0, 0.0)));
    f.host.think(&mut f.store, client.base + client.late);
    fill(&mut f, &mut client, 40..43);
    client.late = ms(5000);
    press(&mut f, &mut client, 6, near);
    // The pool-3 press's draw, then the dropped RPC's.
    let _ = (draws.next_u64(), draws.next_u64());
    let draw = fired(&drain(&mut to_alice))
        .pop()
        .and_then(|(draw, ..)| draw);
    assert_eq!(draw, Some(draws.next_u64() as i64));
}

/// A multishot's one shot fires the row its pool meets, then spends it.
#[test]
fn multishot_fires_pool_row() {
    use libretrv_content::tables::{
        AbilityUse, EffectDetail, FUEL_CHANGE_COMPONENT, FuelDef, FuelDefs, FuelMode,
        MULTISHOT_USE, Multishot, MultishotRow, Prefab, Shooter, UseKind, prefab_key,
    };
    use libretrv_entity::{UpdateView, Val, wires::TRANSFORM};
    use libretrv_world::abilities::Prediction;
    const MULTI: &str = "abilities/zq/multishot";
    const CHARGE: &str = "abilities/zq/charge";
    const SHOT: &str = "abilities/zq/multishot_bullet";
    let row = |spend, threshold, yaws: &[f32]| MultishotRow {
        spend,
        threshold,
        yaws: yaws.to_vec(),
    };
    let multishot = Multishot {
        shooter: Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![prefab_key(SHOT)],
            fuel_type: 9,
            cooldown: 0.5,
            ..Shooter::default()
        },
        rows: vec![
            row(0.0, 0.0, &[0.0]),
            row(1.0, 10.0, &[0.0, 3.0, -3.0]),
            row(5.0, 24.0, &[0.0, 9.0, -9.0, 18.0, -18.0, 27.0, -27.0]),
        ],
        unread: false,
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(MULTI),
            components: vec![MULTISHOT_USE],
            slot_type: Some(1),
            kind: UseKind::Multishot(multishot),
            ..AbilityUse::default()
        },
        free_cast(CHARGE, Some(2), &["zq/charge"]),
    ];
    let fuel = EffectDetail::Fuel {
        kind: 9,
        amount: 12.0,
    };
    let charge = effect_prefab("zq/charge", vec![FUEL_CHANGE_COMPONENT], f32::MIN, fuel);
    let bullet = Prefab {
        path: prefab_key(SHOT),
        ..wearing_bullet()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, vec![charge, bullet], |c| {
        let radiance = FuelDef {
            max: 50.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        c.fuels = FuelDefs::from_defs([(9, radiance)]);
    });
    let mut client = PickerClient::new(&f);
    let (multi, charge) = (bar_id(&f, MULTI), bar_id(&f, CHARGE));
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0], at[1], at[2] - 11.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The multishot's bullets in `told`, in order: each's draw and heading off +z in degrees.
    let fired = |told: &[RawMessage]| {
        let spawns = told
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(SHOT));
        let fired = spawns.map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let Some(Val::Floats(velocity)) = view.component(TRANSFORM).unwrap().field(1) else {
                panic!("no velocity");
            };
            let heading = velocity[0].atan2(velocity[2]).to_degrees();
            (spawn.unknown_7, (heading * 10.0).round() / 10.0)
        });
        fired.collect::<Vec<_>>()
    };
    // Its bullets' spawns in `told`, whole.
    let spawns = |told: &[RawMessage]| -> Vec<RawMessage> {
        let shot = |m: &&RawMessage| {
            let spawn = wire::WorldSpawnEntity::from_raw(m).ok();
            spawn.is_some_and(|spawn| spawn.asset_path.as_deref() == Some(SHOT))
        };
        told.iter().filter(shot).cloned().collect()
    };
    let ms = Duration::from_millis;
    let near = [at[0], at[1] + 1.5, at[2]];
    let mut draws = Prediction::new(41);
    let mut to = (to_alice, to_bob);
    // After `charges` presses of the charge, a press of M at `late`: what each is told of it.
    let shoot =
        |f: &mut Fixture, client: &mut PickerClient, to: &mut (_, _), counter, charges, late| {
            client.late = ms(late);
            for n in 0..charges {
                client.begin(f, charge, 10 * counter + n, CHARGE);
                client.end(f, 10 * counter + n);
            }
            drain(&mut to.0);
            client.begin(f, multi, counter, MULTI);
            let aim = [Param::Vec3f(near), Param::Vec3f([0.0, 0.0, 1.0])];
            let on = net_event::MULTISHOT_COMPONENT;
            client.rpc(f, "SetProjectileOrigin", on, multi, counter, &aim);
            client.end(f, counter);
            let (told, seen) = (drain(&mut to.0), drain(&mut to.1));
            assert_eq!(spawns(&seen), spawns(&told));
            told
        };
    // The bullets of `yaws` with the next draws, in order.
    let mut volley = |yaws: &[f32]| -> Vec<_> {
        (yaws.iter())
            .map(|&yaw| (Some(draws.next_u64() as i64), yaw))
            .collect()
    };
    let spent = |told: &[RawMessage]| fuel_told(told).into_iter().map(|t| t.1).collect::<Vec<_>>();
    // Ticks every 40 ms from `from` to `to`, which run the queue and the cooldowns.
    let base = client.base;
    let pass = |f: &mut Fixture, from: u64, to: u64| {
        for at in (from..=to).step_by(40) {
            f.host.think(&mut f.store, base + ms(at));
        }
    };
    pass(&mut f, 0, 0);
    // Pool 0: one bullet, one draw, nothing told of the pool.
    let told = shoot(&mut f, &mut client, &mut to, 1, 0, 0);
    assert_eq!(fired(&told), volley(&[0.0]));
    assert!(spent(&told).is_empty());
    // Pool 12: three, in the row's order, then 12 to 11.
    pass(&mut f, 40, 1_000);
    let told = shoot(&mut f, &mut client, &mut to, 2, 1, 1_000);
    assert_eq!(fired(&told), volley(&[0.0, 3.0, -3.0]));
    assert_eq!(spent(&told), [(9, 12.0, 11.0)]);
    let spawn = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).is_ok();
    let changed = |m: &RawMessage| !fuel_told(std::slice::from_ref(m)).is_empty();
    assert!(told.iter().rposition(spawn) < told.iter().position(changed));
    // Pool 35: seven, then 35 to 30.
    pass(&mut f, 1_040, 2_000);
    let told = shoot(&mut f, &mut client, &mut to, 3, 2, 2_000);
    let seven = [0.0, 9.0, -9.0, 18.0, -18.0, 27.0, -27.0];
    assert_eq!(fired(&told), volley(&seven));
    assert_eq!(spent(&told), [(9, 35.0, 30.0)]);
    // 0.4 s on, within the cooldown: queued with its shot, which fires at the cooldown's end.
    let told = shoot(&mut f, &mut client, &mut to, 4, 0, 2_400);
    assert!(fired(&told).is_empty() && spent(&told).is_empty());
    pass(&mut f, 2_400, 2_600);
    let (told, seen) = (drain(&mut to.0), drain(&mut to.1));
    assert_eq!(fired(&told), volley(&seven));
    assert_eq!(spawns(&seen), spawns(&told));
    assert_eq!(spent(&told), [(9, 30.0, 25.0)]);
    assert!(told.iter().rposition(spawn) < told.iter().position(changed));
    // Within the next cooldown past its deadline: cancelled, nothing fired nor spent.
    let told = shoot(&mut f, &mut client, &mut to, 5, 0, 2_640);
    pass(&mut f, 2_640, 2_880);
    let told = [told, drain(&mut to.0)].concat();
    assert!(told.contains(&protocol::cancel_interaction(41, 5)));
    assert!(fired(&told).is_empty() && spent(&told).is_empty());
    // The pool is still 25, and the next shot draws after the cancelled one's seven.
    let _ = volley(&seven);
    pass(&mut f, 2_920, 4_000);
    let told = shoot(&mut f, &mut client, &mut to, 6, 0, 4_000);
    assert_eq!(fired(&told), volley(&seven));
    assert_eq!(spent(&told), [(9, 25.0, 20.0)]);
}

/// A polymorph tells its rig and set at its start and the class's at its end.
#[test]
fn polymorph_tells_rig_then_class() {
    use libretrv_content::tables::{
        ClassChannels, EffectDetail, POLYMORPH_COMPONENT, Polymorph, SLOT_SWAP_COMPONENT, SlotSwap,
    };
    use libretrv_entity::{ComponentView, Val};
    const AVATAR: &str = "abilities/zq/avatar";
    const BUFFED: &str = "abilities/zq/buffed_flame";
    const FORM: &str = "abilities/zq/avatar_form";
    const SWAP: &str = "abilities/zq/avatar_swap";
    const FORM_SET: &str = "zq_form.gsf";
    let effect = |path, component, detail| effect_prefab(path, vec![component], 15.0, detail);
    let form = Polymorph {
        animations: FORM_SET.to_owned(),
        skeleton: PET_SKELETON.to_owned(),
        costume: PET_SKELETON.to_owned(),
        hides: true,
        footsteps: 3,
        unread: false,
        ..Polymorph::default()
    };
    let swap = SlotSwap {
        plays: 19,
        picker: 17,
        ends_at_begin: false,
        ends_mid_use: true,
    };
    let prefabs = vec![
        effect(FORM, POLYMORPH_COMPONENT, EffectDetail::Polymorph(form)),
        effect(SWAP, SLOT_SWAP_COMPONENT, EffectDetail::SlotSwap(swap)),
    ];
    let (buffed, path) = zq_channel(BUFFED, Vec::new(), ten(), "zq_form");
    let more = vec![free_cast(AVATAR, Some(3), &[FORM, SWAP]), buffed];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, |c| {
        c.channels = ClassChannels::from_iter([((BUFFED.to_owned(), FORM_SET.to_owned()), path)])
            .with_set("bard", "zq_medium.gsf");
    });
    assert!(f.host.registry.content().abilities.engine_ready(AVATAR));
    let mut client = PickerClient::new(&f);
    let (picker, avatar) = (bar_id(&f, BARE_PICKER), bar_id(&f, AVATAR));
    let alice = f.host.members[&SessionId(1)].account;
    let at = [f.spawn[0] + 6.0, f.spawn[1], f.spawn[2]];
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
    // The one update of the look each side gets: its set, its rig's skeleton and parts, its steps.
    let look = |told: &[RawMessage]| {
        let of_alice = |message: &&RawMessage| {
            wire::WorldEntityUpdate::from_raw(message)
                .is_ok_and(|update| update.entity_or_container_id == 41)
        };
        let looks: Vec<_> = told
            .iter()
            .filter(of_alice)
            .map(update_components)
            .filter(|parts| parts.iter().any(|(wire, _)| *wire == 0x52))
            .collect();
        assert_eq!(looks.len(), 1, "one update of the look");
        let body = |wire| &looks[0].iter().find(|(own, _)| *own == wire).unwrap().1;
        let set = ComponentView::parse(0x52, body(0x52)).unwrap().field(0);
        let rig = ComponentView::parse(0x50, body(0x50)).unwrap();
        let Some(Val::Map(parts)) = rig.field(1) else {
            panic!("the rig's parts");
        };
        let blueprints = parts.into_iter().filter_map(|(_, part)| match part {
            Val::Obj(part) => part.get(0, 0).cloned(),
            _ => None,
        });
        let steps = ComponentView::parse_delta(0xb8, body(0xb8)).unwrap();
        let steps = steps.fields(0).contains(&0).then(|| steps.field(0));
        (set, rig.field(0), blueprints.collect::<Vec<_>>(), steps)
    };
    let str = |text: &str| Some(Val::Str(text.to_owned()));
    let plays = |slot: u8| vec![vec![(0x144, vec![0x1e, 0x00, slot * 2, 0x1e])]];
    let hides = |mask| [4, 5].map(|slot| protocol::slot_hide_update(41, slot, mask));
    let (ms, base) = (Duration::from_millis, client.base);
    client.begin(&mut f, avatar, 1, AVATAR);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let wing = vec![Val::Str("C_P_zq_pet_wing".into())];
    let formed = (
        str(FORM_SET),
        str(PET_SKELETON),
        wing,
        Some(Some(Val::Int(3))),
    );
    assert_eq!(look(&seen), formed);
    assert_eq!(look(&told), formed);
    assert!(hides(2).iter().all(|hide| seen.contains(hide)));
    assert_eq!(bar_patches(&told), plays(19));
    // A press plays the channel at 19, posed on the form's set.
    client.late = ms(1000);
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 19);
    f.host.think(&mut f.store, base + ms(1110));
    let health = |told: &[RawMessage]| {
        told.iter()
            .filter_map(set_health)
            .any(|(id, _)| id == ahead)
    };
    assert!(
        health(&drain(&mut to_alice)),
        "a tick posed on the form's set"
    );
    drain(&mut to_bob);
    // At 15 s, mid-hold.
    f.host.think(&mut f.store, base + ms(15_100));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let (set, skeleton, parts, steps) = look(&seen);
    let class = (str("zq_medium.gsf"), str("zq_medium.skeleton.gr2"));
    assert_eq!((set, skeleton), class);
    assert!(
        parts.contains(&Val::Str("C_P_zq_torso".into())),
        "{parts:?}"
    );
    assert_eq!(steps, Some(Some(Val::Int(1))));
    assert!(hides(0).iter().all(|hide| seen.contains(hide)));
    assert_eq!(bar_patches(&told), plays(18));
    let cancel = protocol::cancel_interaction(41, 2);
    assert_eq!(seen.iter().filter(|m| **m == cancel).count(), 1);
    assert!(!seen.contains(&protocol::end_interaction(41)));
    // A switch in the form: its own update, the rig in it once.
    client.late = ms(20_000);
    client.begin(&mut f, avatar, 3, AVATAR);
    drain(&mut to_bob);
    f.host
        .purchase_class(&mut f.store, SessionId(1), "knight")
        .unwrap();
    f.host.think(&mut f.store, base + ms(21_000));
    let seen = drain(&mut to_bob);
    assert_eq!(deltas(&seen, 41, 0x50).len(), 1, "no second rig");
    assert_eq!(deltas(&seen, 41, 0xb8).len(), 1);
}

/// A form's start tells 0x178 whole with the skin's body for its costume key, as the start dresses
/// the player again (`FUN_1407293d0`, `FUN_140729120`, `FUN_14077dc40`, `FUN_14073ee90`). Its end
/// tells the class's. This covers the Lunar Lancer's transform body on the class's rig with its
/// small head, and the Dracolyte's dragon (f15 empty, its skeleton the key) on the dragon's rig.
#[test]
fn dracolyte_body_then_class_body() {
    use libretrv_content::tables::{EffectDetail, POLYMORPH_COMPONENT, Polymorph};
    use libretrv_entity::{Change, ComponentView, Val};
    // The Lunar Lancer's huge head: a form dressed with another body keeps the class's rig and
    // draws the head at that body's scale, with 0x178.
    let (moon, dragon) = ("abilities/zq/moonform", "abilities/zq/dragonform");
    let form = |path: &str, skeleton: &str, costume: &str| {
        let form = EffectDetail::Polymorph(Polymorph {
            animations: "zq_form.gsf".to_owned(),
            skeleton: skeleton.to_owned(),
            costume: costume.to_owned(),
            ..Polymorph::default()
        });
        effect_prefab(
            &format!("{path}_effect"),
            vec![POLYMORPH_COMPONENT],
            2.0,
            form,
        )
    };
    let cast = |path: &str, slot| free_cast(path, Some(slot), &[&format!("{path}_effect")]);
    let prefabs = vec![
        form(moon, "zq_medium.skeleton.gr2", TRANSFORM_SKELETON),
        form(dragon, PET_SKELETON, PET_SKELETON),
    ];
    let more = vec![cast(moon, 3), cast(dragon, 2)];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(more, prefabs, |_| {});
    let mut client = PickerClient::new(&f);
    let (ms, base) = (Duration::from_millis, client.base);
    let (moon_id, dragon_id) = (bar_id(&f, moon), bar_id(&f, dragon));
    drain(&mut to_alice);
    drain(&mut to_bob);
    // Whether the rig's change sets a skeleton, each part's blueprint and scale it puts in, and
    // 0x178's parts' blueprints and head scale.
    let look = |told: &[RawMessage]| {
        let rigs = deltas(told, 41, 0x50);
        assert_eq!(rigs.len(), 1, "one rig change");
        let rig = ComponentView::parse_delta(0x50, &rigs[0]).unwrap();
        let parts = rig.patch(0, 1).into_iter().flat_map(|patch| patch.entries);
        let parts = parts.filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(part)) => {
                Some((part.get(0, 0)?.clone(), part.get(0, 3).cloned()))
            }
            _ => None,
        });
        let body = deltas(told, 41, 0x178).first().map(|body| {
            let body = ComponentView::parse(0x178, body).unwrap();
            let Some(Val::List(parts)) = body.field(1) else {
                panic!("0x178's parts");
            };
            let parts = parts.into_iter().filter_map(|part| match part {
                Val::Obj(part) => part.get(0, 0).cloned(),
                _ => None,
            });
            (parts.collect::<Vec<_>>(), body.field(2))
        });
        (rig.fields(0).contains(&0), parts.collect::<Vec<_>>(), body)
    };
    let str = |text: &str| Val::Str(text.to_owned());
    let (head, torso) = (str(TRANSFORM_HEAD), str("C_P_zq_transform_torso"));
    client.begin(&mut f, moon_id, 1, moon);
    for told in [drain(&mut to_alice), drain(&mut to_bob)] {
        let (skeleton, parts, body) = look(&told);
        assert!(!skeleton, "the class's rig kept");
        // The torso's 1 is the part's default, left out.
        let drawn = [(head.clone(), Some(Val::F32(0.25))), (torso.clone(), None)];
        assert!(drawn.iter().all(|part| parts.contains(part)), "{parts:?}");
        let transform = vec![head.clone(), torso.clone()];
        assert_eq!(body, Some((transform, Some(Val::F32(0.25)))));
    }
    f.host.think(&mut f.store, base + ms(2_200));
    let (_, parts, body) = look(&drain(&mut to_bob));
    assert!(parts.iter().any(|(part, _)| *part == str("C_P_zq_torso")));
    let (parts, scale) = body.expect("the class's 0x178");
    assert!(parts.contains(&str("C_P_zq_torso")) && scale == Some(Val::F32(0.5)));
    drain(&mut to_alice);
    // The dragon's: its rig, and 0x178 its body, the pet's wing at the default head scale; at
    // its end the class's again.
    client.late = ms(3_000);
    client.begin(&mut f, dragon_id, 2, dragon);
    for told in [drain(&mut to_alice), drain(&mut to_bob)] {
        let (skeleton, _, body) = look(&told);
        assert!(skeleton, "the dragon's rig");
        let wing = vec![str("C_P_zq_pet_wing")];
        assert_eq!(body, Some((wing, Some(Val::F32(1.0)))));
    }
    f.host.think(&mut f.store, base + ms(5_200));
    let (skeleton, _, body) = look(&drain(&mut to_bob));
    let (parts, scale) = body.expect("the class's 0x178");
    assert!(skeleton && parts.contains(&str("C_P_zq_torso")) && scale == Some(Val::F32(0.5)));
}
