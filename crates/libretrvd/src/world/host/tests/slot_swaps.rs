//! Slot swaps and a dash's aim.

use super::*;

/// The made-up kit beside the bare picker: two items the picker may be swapped to, at 23 and 19,
/// and self-casts that swap it to them.
const SWAP_BLADES: &str = "abilities/zq/blades";
const SWAP_THROW: &str = "abilities/zq/throw";
const SWAP_MARK: &str = "abilities/zq/mark";
const SWAP_FLIP: &str = "abilities/zq/flip";
const SWAP_VANISH: &str = "abilities/zq/vanish";

/// The s1.f10 of each slot swap the 0x102 updates of Alice in `messages` add.
fn swapped_from(messages: &[RawMessage]) -> Vec<Option<libretrv_entity::Val>> {
    use libretrv_content::tables::SLOT_SWAP_COMPONENT;
    use libretrv_entity::ComponentView;
    let (added, _) = f1_patches(messages, 41);
    let swaps = added.iter().flat_map(|(_, _, overrides)| overrides);
    let swaps = swaps.filter(|(wire, _)| *wire == SLOT_SWAP_COMPONENT);
    let f10 =
        |(wire, own): &(u64, Vec<u8>)| ComponentView::parse_delta(*wire, own).unwrap().get(1, 10);
    swaps.map(f10).collect()
}

/// A slot swap lays its slot over the picker until it or its parent goes.
#[test]
fn slot_swap_overlays_picker() {
    use libretrv_content::tables::{
        APPLY_EFFECTS_COMPONENT, AbilityUse, ApplyEffects, EffectDetail, FUEL_CHANGE_COMPONENT,
        FUEL_PICK_USE, FuelPick, Prefab, REMOVABLE_COMPONENT, SLOT_SWAP_COMPONENT, SlotSwap,
        UseKind, prefab_key,
    };
    use libretrv_entity::{ComponentView, Val};
    use std::slice;
    let swap = |path: &str, plays, duration, ends_at_begin| {
        let swap = EffectDetail::SlotSwap(SlotSwap {
            plays,
            picker: 17,
            ends_at_begin,
            ends_mid_use: true,
        });
        effect_prefab(path, vec![SLOT_SWAP_COMPONENT], duration, swap)
    };
    let item = |path: &str, slot, kind: UseKind| AbilityUse {
        path: prefab_key(path),
        components: kind.component().into_iter().collect(),
        slot_type: Some(slot),
        kind,
        ..AbilityUse::default()
    };
    let cast = |path, slot, effect| free_cast(path, Some(slot), &[effect]);
    let more = vec![
        item(SWAP_BLADES, 23, UseKind::Melee(Default::default())),
        item(SWAP_THROW, 19, UseKind::Melee(Default::default())),
        item("abilities/zq/broken", 30, UseKind::Other(0x7E2)),
        cast(SWAP_MARK, 2, "abilities/zq/mark_swap"),
        cast(SWAP_FLIP, 1, "abilities/zq/flip_swap"),
        cast(SWAP_VANISH, 3, "abilities/zq/vanish_swap"),
    ];
    // The flip's swap is refreshable (base f6), as the install's `shadow_flip_effect_swap`.
    let mut flip_swap = swap("abilities/zq/flip_swap", 19, -1.0, true);
    flip_swap.refreshes.refreshable = true;
    let prefabs = vec![
        swap("abilities/zq/mark_swap", 23, 8.0, false),
        flip_swap,
        swap("abilities/zq/vanish_swap", 30, -1.0, false),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let content = Arc::clone(f.host.registry.content());
    assert!(content.abilities.engine_ready(SWAP_MARK));
    let vanish = content.abilities.readiness(SWAP_VANISH).unwrap();
    assert_eq!(vanish.unread, [prefab_key("abilities/zq/vanish_swap")]);
    let mut client = PickerClient::new(&f);
    let (alice, picker) = (SessionId(1), bar_id(&f, BARE_PICKER));
    let (mark, flip) = (bar_id(&f, SWAP_MARK), bar_id(&f, SWAP_FLIP));
    let plays = |slot: u8| vec![vec![(0x144, vec![0x1e, 0x00, slot * 2, 0x1e])]];
    let swung = |client: &mut PickerClient, path: &str| {
        let due = tokio::time::Instant::now() + Duration::from_secs(1);
        let attacks = client.actions.attacks(due);
        attacks
            .iter()
            .any(|attack| attack.ability.as_deref() == Some(path.as_bytes()))
    };
    client.begin(&mut f, mark, 1, SWAP_MARK);
    let told = drain(&mut to_alice);
    assert_eq!(bar_patches(&told), plays(23));
    assert_eq!(swapped_from(&told), [Some(libretrv_entity::Val::Int(18))]);
    assert_eq!(bar_patches(&drain(&mut to_bob)), [vec![]]);
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 23);
    assert!(swung(&mut client, SWAP_BLADES));
    let cancel = protocol::cancel_interaction(41, 2);
    assert!(!drain(&mut to_alice).contains(&cancel));
    drain(&mut to_bob);
    // At 8 s, mid-hold.
    let inbox = f.host.inbox(alice).unwrap();
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(8100));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(bar_patches(&told), plays(18));
    assert_eq!(bar_patches(&seen), [vec![]]);
    assert!(told.contains(&cancel) && seen.contains(&cancel));
    assert_eq!(inbox.take_stopped(), [2]);
    // A second swap ends the first at once.
    client.begin(&mut f, mark, 3, SWAP_MARK);
    assert_eq!(bar_patches(&drain(&mut to_alice)), plays(23));
    client.begin(&mut f, flip, 4, SWAP_FLIP);
    let told = drain(&mut to_alice);
    assert_eq!(f1_changes(&told, 41).1.len(), 1);
    assert_eq!(bar_patches(&told), plays(19));
    // Its f2: the begin of what it plays gives the picker back, the use holding.
    client.begin(&mut f, picker, 5, BARE_PICKER);
    client.verify(&mut f, picker, 5, 19);
    assert!(swung(&mut client, SWAP_THROW));
    let told = drain(&mut to_alice);
    assert_eq!(bar_patches(&told), plays(18));
    let cancel = protocol::cancel_interaction(41, 5);
    assert!(!told.contains(&cancel));
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(8200));
    let told = drain(&mut to_alice);
    assert_eq!(f1_changes(&told, 41).1.len(), 1);
    assert!(bar_patches(&told).is_empty() && !told.contains(&cancel));
    // A swap's start ends the use of what its picker played before it: the cast that applied it
    // interrupted that use, so its swings stop and nothing is cancelled.
    client.begin(&mut f, picker, 6, BARE_PICKER);
    client.verify(&mut f, picker, 6, 18);
    client.begin(&mut f, mark, 7, SWAP_MARK);
    let cancel = protocol::cancel_interaction(41, 6);
    assert!(!drain(&mut to_alice).contains(&cancel) && !drain(&mut to_bob).contains(&cancel));
    assert_eq!(inbox.take_stopped(), [6]);
    // The 0x12E's CanApply: while the flip's swap holds, the mark's, of f6
    // false, is refused, its begin cancelled with no patch to 23, both begun before one think and
    // one after the other.
    let base = client.base + Duration::from_secs(20);
    let at = |n| base + Duration::from_millis(n);
    for (start, counter, apart) in [(0, 9, false), (1_000, 12, true)] {
        push(&f, begin(flip, counter - 1, SWAP_FLIP), at(start));
        if apart {
            f.host.think(&mut f.store, at(start));
            assert!(bar_patches(&drain(&mut to_alice)).contains(&plays(19)[0]));
        }
        push(&f, begin(mark, counter, SWAP_MARK), at(start + 100));
        f.host.think(&mut f.store, at(start + 100));
        f.host.think(&mut f.store, at(start + 400));
        let told = drain(&mut to_alice);
        assert!(told.contains(&protocol::cancel_interaction(41, counter)));
        assert!(!bar_patches(&told).contains(&plays(23)[0]));
        if !apart {
            client.late = Duration::from_millis(20_500);
            client.begin(&mut f, picker, 10, BARE_PICKER);
            client.verify(&mut f, picker, 10, 19);
            client.end(&mut f, 10);
            f.host.think(&mut f.store, at(600));
            let told = drain(&mut to_alice);
            assert_eq!(bar_patches(&told), plays(18));
            assert_eq!(f1_changes(&told, 41).1.len(), 1);
        }
    }
    // A ghost form: a click on the icon of a swap's held parent mid-use ends both, the picker back
    // to 18 and the swinging use cancelled for both players.
    const GHOST: &str = "abilities/zq/ghost";
    const GHOST_FORM: &str = "abilities/zq/ghost_form";
    const GHOST_SWAP: &str = "abilities/zq/ghost_swap";
    let effect = |path: &str, component, removable, detail| {
        let mut made = effect_prefab(path, vec![component, REMOVABLE_COMPONENT], -1.0, detail);
        made.effect.as_mut().unwrap().base.removable = removable;
        made
    };
    let swap = SlotSwap {
        plays: 23,
        picker: 17,
        ends_at_begin: false,
        ends_mid_use: true,
    };
    let list = ApplyEffects {
        effects: vec![prefab_key(GHOST_SWAP)],
        field_7: Vec::new(),
        held: true,
        ends_children: true,
        to_owner: false,
        ends_at_begin: false,
        delay: 0.0,
        icon: "ui/zq/ghost.png".into(),
    };
    let prefabs = vec![
        effect(
            GHOST_FORM,
            APPLY_EFFECTS_COMPONENT,
            true,
            EffectDetail::Apply(list),
        ),
        effect(
            GHOST_SWAP,
            SLOT_SWAP_COMPONENT,
            false,
            EffectDetail::SlotSwap(swap),
        ),
    ];
    let cast = free_cast(GHOST, Some(2), &[GHOST_FORM]);
    let melee = UseKind::Melee(Default::default());
    let blades = AbilityUse {
        path: prefab_key(SWAP_BLADES),
        components: melee.component().into_iter().collect(),
        slot_type: Some(23),
        kind: melee,
        ..AbilityUse::default()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![blades, cast], prefabs);
    assert!(f.host.registry.content().abilities.engine_ready(GHOST));
    let mut client = PickerClient::new(&f);
    let (alice, picker, ghost) = (SessionId(1), bar_id(&f, BARE_PICKER), bar_id(&f, GHOST));
    client.begin(&mut f, ghost, 1, GHOST);
    let told = drain(&mut to_alice);
    assert_eq!(bar_patches(&told), plays(23));
    let (added, _) = f1_changes(&told, 41);
    let form = (added.iter())
        .find(|(_, prefab, ..)| *prefab == prefab_key(GHOST_FORM))
        .map(|(id, ..)| *id)
        .expect("the ghost form");
    client.begin(&mut f, picker, 2, BARE_PICKER);
    client.verify(&mut f, picker, 2, 23);
    let due = tokio::time::Instant::now() + Duration::from_secs(1);
    let attacks = client.actions.attacks(due);
    assert!(
        attacks
            .iter()
            .any(|a| a.ability.as_deref() == Some(SWAP_BLADES.as_bytes()))
    );
    drain(&mut to_alice);
    drain(&mut to_bob);
    let inbox = f.host.inbox(alice).unwrap();
    f.host.click_off(&mut f.store, alice, form as i64);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(f1_changes(&told, 41).1.len(), 2);
    assert_eq!(bar_patches(&told), plays(18));
    assert_eq!(bar_patches(&seen), [vec![]]);
    let cancel = protocol::cancel_interaction(41, 2);
    assert!(told.contains(&cancel) && seen.contains(&cancel));
    assert_eq!(inbox.take_stopped(), [2]);
    // A fuel picker a swap lays over the bare picker plays the tier its fuel reaches, its owner
    // told `SetActiveInteractable` after each `OnFuelChanged`.
    const THROW: &str = "abilities/zq/throw";
    const TIER_A: &str = "abilities/zq/throw_1";
    const TIER_B: &str = "abilities/zq/throw_2";
    const CHARGE: &str = "abilities/zq/charge";
    const STAR: &str = "abilities/zq/star";
    // A held swap {f8 19, f2} and a 0x20C {2, +1}, which self-casts apply.
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let (plays, picker, ends_at_begin, ends_mid_use) = (19, 17, true, true);
    let swap = EffectDetail::SlotSwap(SlotSwap {
        plays,
        picker,
        ends_at_begin,
        ends_mid_use,
    });
    let fuel = EffectDetail::Fuel {
        kind: 2,
        amount: 1.0,
    };
    let prefabs = vec![
        effect("zq/flip_swap", SLOT_SWAP_COMPONENT, -1.0, swap),
        effect("zq/charge", FUEL_CHANGE_COMPONENT, f32::MIN, fuel),
        wearing_bullet(),
        Prefab {
            path: prefab_key(STAR),
            ..wearing_bullet()
        },
    ];
    let cast = |path, slot, effect| free_cast(path, Some(slot), &[effect]);
    let tier = |path: &str, bullet: &str| {
        let mut ability = AbilityUse {
            slot_type: Some(24),
            ..engine_shooter(path)
        };
        if let UseKind::Shooter(shooter) = &mut ability.kind {
            shooter.bullets = vec![prefab_key(bullet)];
            (shooter.fuel_type, shooter.fuel_amount) = (2, -1.0);
        }
        ability
    };
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(1.0, prefab_key(TIER_A)), (2.0, prefab_key(TIER_B))],
        ..FuelPick::default()
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(THROW),
            components: vec![FUEL_PICK_USE],
            slot_type: Some(19),
            kind: UseKind::FuelPick(pick),
            ..AbilityUse::default()
        },
        tier(TIER_A, "abilities/zq/wearing_bullet"),
        tier(TIER_B, STAR),
        cast(SWAP_FLIP, 1, "zq/flip_swap"),
        cast(CHARGE, 2, "zq/charge"),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(more, prefabs);
    let mut client = PickerClient::new(&f);
    let (picker, throw) = (bar_id(&f, BARE_PICKER), bar_id(&f, THROW));
    let (flip, charge) = (bar_id(&f, SWAP_FLIP), bar_id(&f, CHARGE));
    let (a, b) = (bar_id(&f, TIER_A), bar_id(&f, TIER_B));
    let at = |messages: &[RawMessage], wanted: &RawMessage| {
        messages.iter().position(|m| m == wanted).unwrap()
    };
    let fuel_at = |messages: &[RawMessage], change: (f32, f32)| {
        let told = |m: &RawMessage| {
            fuel_told(slice::from_ref(m))
                .first()
                .map(|t| (t.1.1, t.1.2))
        };
        messages
            .iter()
            .position(|m| told(m) == Some(change))
            .unwrap()
    };
    let star = |messages: &[RawMessage], bullet: &str| {
        let spawns = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok();
        let path = Some(prefab_key(bullet));
        messages
            .iter()
            .position(|m| spawns(m).is_some_and(|s| s.asset_path == path))
    };
    let once = |f: &mut Fixture, client: &mut PickerClient, item, counter, path: &str| {
        client.begin(f, item, counter, path);
        client.end(f, counter);
    };
    let active = |tier: &str| protocol::active_interactable(41, throw, &prefab_key(tier));
    // The pick follows each change, after its event.
    once(&mut f, &mut client, charge, 1, CHARGE);
    let told = drain(&mut to_alice);
    assert!(fuel_at(&told, (0.0, 1.0)) < at(&told, &active(TIER_A)));
    assert!(!drain(&mut to_bob).contains(&active(TIER_A)));
    once(&mut f, &mut client, charge, 2, CHARGE);
    assert!(drain(&mut to_alice).contains(&active(TIER_B)));
    // At 2 the swapped picker plays B, under B's id; its shot empties the pool, silently.
    once(&mut f, &mut client, flip, 3, SWAP_FLIP);
    client.begin(&mut f, picker, 4, BARE_PICKER);
    client.verify(&mut f, picker, 4, 19);
    drain(&mut to_alice);
    drain(&mut to_bob);
    client.shoot(&mut f, b, 4);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(star(&seen, STAR).unwrap() < fuel_at(&seen, (2.0, 0.0)));
    assert!(fuel_at(&told, (2.0, 0.0)) < at(&told, &active("")));
    assert!(fuel_at(&seen, (2.0, 0.0)) < at(&seen, &protocol::end_interaction(41)));
    let cancel = protocol::cancel_interaction(41, 4);
    assert!(!told.contains(&cancel) && !seen.contains(&cancel));
    // At 2 again, the client names A, which plays.
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(100));
    once(&mut f, &mut client, charge, 5, CHARGE);
    once(&mut f, &mut client, charge, 6, CHARGE);
    once(&mut f, &mut client, flip, 7, SWAP_FLIP);
    client.begin(&mut f, picker, 8, BARE_PICKER);
    client.verify(&mut f, picker, 8, 19);
    drain(&mut to_bob);
    client.shoot(&mut f, a, 8);
    let seen = drain(&mut to_bob);
    let bullet = star(&seen, "abilities/zq/wearing_bullet");
    assert!(bullet.unwrap() < fuel_at(&seen, (2.0, 0.0)) && star(&seen, STAR).is_none());
    // A and B unbound, at the last roles: a newcomer sees them last on Alice's bar, after the
    // kit's other items in bar order.
    let body = f.host.equipment(&mut f.store, SessionId(1), None).unwrap();
    let equipment = ComponentView::parse(0x84, &body).unwrap();
    let Some(Val::List(bound)) = equipment.get(0, 0) else {
        panic!("the bindings");
    };
    assert_eq!(bound[24], Val::Int(-1));
    let bar = [picker, bar_id(&f, BARE_SWORD), throw, flip, charge, a, b];
    assert_eq!(shown_bar(&mut f), bar);
}

/// A dash's aim reaches the engine and the others, and its end pays 45.
#[test]
fn dash_aim_reaches_engine() {
    use libretrv_content::tables::{
        AbilityUse, DASH_COMPONENT, DamageInfo, Dash, UseKind, prefab_key,
    };
    const DASH: &str = "abilities/zq/dash";
    let hit = hit_of(DamageInfo::DEFAULT);
    let dash = AbilityUse {
        path: prefab_key(DASH),
        components: vec![DASH_COMPONENT],
        slot_type: Some(1),
        kind: UseKind::Dash(Dash {
            hit: hit.clone(),
            slow: 0.5,
            cost: 45,
            cooldown: 0.0,
        }),
        hits: vec![(DASH_COMPONENT, 1, hit)],
        ..AbilityUse::default()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![dash], Vec::new());
    let mut client = PickerClient::new(&f);
    let item = bar_id(&f, DASH);
    client.begin(&mut f, item, 1, DASH);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let (target, position) = ([40.5, 32.0, 0.5], [0.5, 32.0, 0.5]);
    let aim = [Param::Vec3f(target), Param::Vec3f(position)];
    let on = i64::from(net_event::LEAP_COMPONENT);
    for _ in 0..2 {
        client.rpc(&mut f, net_event::SET_POSITION_TARGET, on, item, 1, &aim);
    }
    let relay = protocol::dash_aim(41, item, target, position);
    assert_eq!(drain(&mut to_bob), [relay]);
    assert!(drain(&mut to_alice).is_empty());
    client.end(&mut f, 1);
    assert!(drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 55)));
}

/// The ids of the items on the bar of player 41, in slot order, as a newcomer sees them.
fn shown_bar(f: &mut Fixture) -> Vec<u64> {
    use libretrv_entity::{EntityView, Val};
    let carol = f.account("Carol");
    let (_, direct) = f.join(3, carol, 43);
    let shown =
        |m: &&RawMessage| reading::parse_player_full_data(m).is_some_and(|p| p.entity == 41);
    let blob = shown_blob(direct.iter().find(shown).unwrap());
    let entity = EntityView::parse(&blob).unwrap();
    let Some(Val::List(slots)) = entity.component(0x194).unwrap().field(0) else {
        panic!("the bar");
    };
    let id = |slot: &Val| match slot {
        Val::Obj(slot) => match slot.get(0, 0) {
            Some(Val::Prefab { id, .. }) => u64::try_from(*id).ok(),
            _ => None,
        },
        _ => None,
    };
    slots.iter().filter_map(id).collect()
}
