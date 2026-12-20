//! Familiars, the ready f30 and fuel picker tiers at a class switch.

use super::*;

/// A familiar comes in the switch's frame, and a minion drops its dressed pieces.
#[test]
fn switch_carries_familiar_undresses_minion() {
    use libretrv_content::tables::{ATTACHED_COMPONENT, AbilityUse, PartEntry, Prefab, RigPiece};
    use libretrv_content::tables::{UseKind, prefab_key};
    use libretrv_entity::wires::{TAGS, TEAM, TRANSFORM};
    use libretrv_entity::{UpdateView, Val};
    use libretrv_world::Dressed;
    const DRAGON: &str = "abilities/zq/dragon";
    const DRAGON_NPC: &str = "abilities/zq/dragon_npc";
    let familiar = AbilityUse {
        path: prefab_key(DRAGON),
        components: vec![0x9A],
        slot_type: Some(28),
        kind: UseKind::Other(0x9A),
        familiar: Some(prefab_key(DRAGON_NPC)),
        ..AbilityUse::default()
    };
    let npc = Prefab {
        path: prefab_key(DRAGON_NPC),
        kind: 0x4E,
        components: vec![0x2E, 0x50, 0x52, ATTACHED_COMPONENT, 0x178, 0x0C, 0xD4],
        attached: Some("AP_pet".to_owned()),
        rig: Some(Box::new(libretrv_content::tables::PrefabRig {
            skeleton: PET_SKELETON.to_owned(),
            set: "zq_pet.gsf".to_owned(),
            ..Default::default()
        })),
        ..Prefab::default()
    };
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit(vec![familiar], vec![npc]);
    let alice = SessionId(1);
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0] + 1.0, at[1], at[2]]);
    f.host.face(alice, std::f32::consts::FRAC_PI_2);
    // Bob's messages of the familiar `id`, and where in them its first spawn, its removal and
    // Alice's bar update come.
    let about = |told: &[RawMessage], id: u64| -> usize {
        let of = |m: &&RawMessage| match wire::WorldSpawnEntity::from_raw(m) {
            Ok(spawn) => spawn.entity_id == Some(id),
            Err(_) => m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(id)),
        };
        told.iter().filter(of).count()
    };
    let first =
        |told: &[RawMessage], pick: &dyn Fn(&RawMessage) -> bool| told.iter().position(pick);
    let bar = |m: &RawMessage| !deltas(std::slice::from_ref(m), 41, 0x194).is_empty();
    let spawned = |m: &RawMessage| {
        wire::WorldSpawnEntity::from_raw(m)
            .is_ok_and(|spawn| spawn.asset_path.as_deref() == Some(DRAGON_NPC))
    };
    f.host.think(&mut f.store, Instant::now());
    let told = drain(&mut to_bob);
    let dragon = told.iter().find(|m| spawned(m)).map(|m| {
        let spawn = wire::WorldSpawnEntity::from_raw(m).unwrap();
        spawn.entity_id.unwrap()
    });
    let dragon = dragon.expect("Alice's familiar at the tick after her join");
    // A switch away: it goes in the switch's frame, before the update.
    f.host
        .purchase_class(&mut f.store, alice, "knight")
        .unwrap();
    let told = drain(&mut to_bob);
    let gone = |m: &RawMessage| {
        m.type_id == wire::WorldEntityPosition::TYPE_ID
            && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(dragon))
    };
    let (gone, update) = (first(&told, &gone), first(&told, &bar));
    assert!(gone.is_some() && gone < update, "{gone:?} {update:?}");
    // The switch to the class: it comes in form A alone, before the update.
    f.host.switch_class(&mut f.store, alice, 16).unwrap();
    let told = drain(&mut to_bob);
    let (came, update) = (first(&told, &spawned), first(&told, &bar));
    assert!(came.is_some() && came < update, "{came:?} {update:?}");
    let spawn = wire::WorldSpawnEntity::from_raw(&told[came.unwrap()]).unwrap();
    let dragon = spawn.entity_id.unwrap();
    let view = UpdateView::parse(&spawn.entity).unwrap();
    let wires: Vec<u64> = view.wires().collect();
    assert_eq!(wires, [TRANSFORM, 0x50, 0x178, TEAM, TAGS]);
    let transform = view.component(TRANSFORM).unwrap();
    assert_eq!(transform.fields(0), [0]);
    let Some(Val::Floats(place)) = transform.field(0) else {
        panic!("its place");
    };
    let behind = [at[0] - 1.0, at[1], at[2]];
    assert!(
        place.iter().zip(behind).all(|(a, b)| (a - b).abs() < 1e-4),
        "{place:?}"
    );
    let wing = Val::Obj(
        libretrv_entity::Obj::new()
            .with(0, Val::Str("C_P_zq_pet_wing".into()))
            .with(1, Val::Str("AP_wing".into())),
    );
    let attachments = view.component(0x178).unwrap();
    assert_eq!(attachments.get(0, 1), Some(Val::List(vec![wing])));
    let team = view.component(TEAM).unwrap();
    assert_eq!(
        (team.field(0), team.field(1)),
        (Some(Val::I64(41)), Some(Val::I64(1)))
    );
    let tag = Val::List(vec![Val::Str(protocol::ALLY_TAG.into())]);
    assert_eq!(view.component(TAGS).unwrap().field(1), Some(tag));
    // Alice walks 10 blocks: nothing of it.
    f.moved(1, [at[0] + 10.0, at[1], at[2]]);
    f.host.think(&mut f.store, Instant::now());
    assert_eq!(about(&drain(&mut to_bob), dragon), 0);
    // Bob's hits kill her and she lives again: nothing of it.
    f.moved(2, [at[0] + 10.5, at[1], at[2]]);
    let mut hit = Instant::now();
    let mut told = Vec::new();
    for _ in 0..20 {
        hit += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, hit);
        told.extend(drain(&mut to_bob));
        if names(&told).iter().any(|name| name == "OnPlayerDeath") {
            break;
        }
    }
    assert!(names(&told).iter().any(|name| name == "OnPlayerDeath"));
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    f.host.respawn(alice);
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    told.extend(drain(&mut to_bob));
    assert!(names(&told).iter().any(|name| name == "OnPlayerResurrect"));
    assert_eq!(about(&told, dragon), 0);
    drain(&mut to_alice);
    // The pieces: a minion's lost parts drop the pieces its owner's skin dressed it with, and a
    // minion of another skeleton or a mob is told as its prefab's rig has it.
    let (f, _, _) = bare_picker_kit(Vec::new(), Vec::new());
    let part = |attach: &str, piece| PartEntry {
        attach: attach.to_owned(),
        share: 0.5,
        sound: String::new(),
        piece,
    };
    let lost = |wing| vec![(0, part("AP_wing", wing)), (1, part("AP_tail", None))];
    let told = |dressed| {
        let event = WorldEvent::MobPartsLost {
            mob: EntityId(900),
            parts: lost(None),
            entries: 2,
            pieces: 0,
            now: true,
            dressed,
        };
        let frames = f
            .host
            .encode(&event, SessionId(1), &Default::default(), None);
        frames
            .into_iter()
            .flat_map(|(frame, _)| frame)
            .collect::<Vec<_>>()
    };
    let dressed = |skeleton: &str| Dressed {
        owner: EntityId(41),
        skeleton: skeleton.to_owned(),
        off: vec!["AP_wing".to_owned(), "AP_tail".to_owned()],
    };
    let wing = RigPiece {
        key: 0,
        model: "C_P_zq_pet_wing".to_owned(),
    };
    let worn = protocol::parts_lost(900, &lost(Some(wing)), (2, 0), true);
    assert_eq!(told(Some(dressed(PET_SKELETON))), worn);
    let plain = protocol::parts_lost(900, &lost(None), (2, 0), true);
    assert_eq!(told(Some(dressed("zq_other.skeleton.gr2"))), plain);
    assert_eq!(told(None), plain);
}

/// A listed class wears its ready f30 from its join, switch and respawn.
#[test]
fn listed_class_keeps_ready_f30() {
    use libretrv_content::tables::{EffectDetail, TAGS_COMPONENT, Trigger, prefab_key};
    use libretrv_entity::{ComponentView, Val};
    const A: &str = "abilities/zq/class_listener";
    const B: &str = "abilities/zq/class_armor";
    const C: &str = "abilities/zq/class_bare";
    const MARKER: &str = "abilities/zq/class_marker";
    let effect = |path, component, detail| effect_prefab(path, vec![component], -1.0, detail);
    let trigger = |unread| {
        EffectDetail::Trigger(Trigger {
            unread,
            ..trigger(MARKER, 20, 0.0)
        })
    };
    let mut listener = effect(A, 0x12C, trigger(Vec::new()));
    listener.components.push(0x2C);
    let mut bare = effect(C, 0x1D2, EffectDetail::Bare);
    bare.components.push(TAGS_COMPONENT);
    bare.tags = vec!["transient".to_owned()];
    let prefabs = vec![
        listener,
        effect(B, 0x12C, trigger(vec![38])),
        bare,
        effect(MARKER, 0x1D2, EffectDetail::Bare),
    ];
    let (mut f, mut to_alice, mut to_bob) = bare_picker_kit_with(vec![], prefabs, |content| {
        let f30 = [A, B, C];
        content.abilities = std::mem::take(&mut content.abilities).with_class_worn("bard", f30);
    });
    let alice = SessionId(1);
    let held = |f: &Fixture| -> Vec<String> {
        let instance = f.host.registry().instance(f.hub).unwrap();
        let on = instance.effects().on(libretrv_world::EntityId(41));
        let mut held: Vec<String> = on.map(|effect| effect.prefab.clone()).collect();
        held.sort();
        held
    };
    let worn = [prefab_key(C), prefab_key(A)];
    assert_eq!(held(&f), worn);
    // A switch out: A ends, as the class's other worn effects do.
    let out = f.host.purchase_class(&mut f.store, alice, "knight");
    let out = out.unwrap().unwrap();
    let (told, seen) = (with_own(&out, drain(&mut to_alice)), drain(&mut to_bob));
    let ended = |told: &[RawMessage]| f1_changes(told, 41).1.len();
    assert_eq!((ended(&told), ended(&seen)), (1, 1));
    assert!(held(&f).is_empty(), "{:?}", held(&f));
    // The switch back: A alone is told, s0 {f0 Alice, f1 0}, and 0x0C names her its caster.
    let back = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    let (told, seen) = (with_own(&back, drain(&mut to_alice)), drain(&mut to_bob));
    for messages in [&told, &seen] {
        let (added, _) = f1_patches(messages, 41);
        let [(_, path, overrides)] = &added[..] else {
            panic!("not A alone: {added:?}");
        };
        assert_eq!(path, &prefab_key(A));
        let (kind, body) = &overrides[0];
        let section = ComponentView::parse_delta(*kind, body).unwrap();
        let s0 = (section.get(0, 0), section.get(0, 1));
        assert_eq!(s0, (Some(Val::I64(41)), Some(Val::I64(0))), "{kind:#x}");
        let (_, team) = overrides.iter().find(|(wire, _)| *wire == 0x0C).unwrap();
        let team = ComponentView::parse_delta(0x0C, team).unwrap();
        assert_eq!(team.get(0, 0), Some(Val::I64(41)));
    }
    assert_eq!(held(&f), worn);
    // Bob's hits kill her and she lives again: one A and one C.
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0] + 0.5, at[1], at[2]]);
    let mut hit = Instant::now();
    let mut told = Vec::new();
    for _ in 0..20 {
        hit += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, hit);
        told.extend(drain(&mut to_bob));
        if names(&told).iter().any(|name| name == "OnPlayerDeath") {
            break;
        }
    }
    assert!(names(&told).iter().any(|name| name == "OnPlayerDeath"));
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    f.host.respawn(alice);
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    assert!(
        names(&drain(&mut to_bob))
            .iter()
            .any(|n| n == "OnPlayerResurrect")
    );
    assert_eq!(held(&f), worn);
    drain(&mut to_alice);
}

/// A switch cools a fuel picker's tiers, and a tier's stats are told as their mods alone.
#[test]
fn switch_cools_fuel_tiers() {
    use libretrv_content::tables::{
        AbilityUse, EffectDetail, FUEL_PICK_USE, FUEL_TIERS_COMPONENT, FuelPick, FuelTiers,
        Modifier, STAT_EFFECT_COMPONENT, StatEffect, UseKind, prefab_key,
    };
    use libretrv_entity::{Change, ComponentView, Val};
    const T: &str = "abilities/zq/stance";
    const S: &str = "abilities/zq/stance_stats";
    const F: &str = "abilities/zq/stance_pick";
    const A: &str = "abilities/zq/stance_a";
    const B: &str = "abilities/zq/stance_b";
    let effect = |path, component, detail| effect_prefab(path, vec![component], -1.0, detail);
    let tiers = EffectDetail::FuelTiers(FuelTiers {
        kind: 2,
        tiers: vec![(0.0, vec![prefab_key(S)])],
        cumulative: false,
        holds_begins: false,
        ends_tiers: true,
    });
    let raise = |stat| Modifier {
        stat,
        op: 1,
        amount: 5.0,
        ..Modifier::read(&Default::default())
    };
    let stats = EffectDetail::Stats(StatEffect {
        modifiers: vec![raise(8), raise(9)],
        holder_is_source: false,
    });
    let prefabs = vec![
        effect(T, FUEL_TIERS_COMPONENT, tiers),
        effect(S, STAT_EFFECT_COMPONENT, stats),
    ];
    let tier = |path: &str, cooldown| {
        let mut ability = AbilityUse {
            slot_type: Some(24),
            ..engine_cast(path)
        };
        if let UseKind::SelfCast(cast) = &mut ability.kind {
            cast.cooldown = cooldown;
        }
        ability
    };
    let pick = FuelPick {
        kind: 2,
        tiers: vec![(0.0, prefab_key(A)), (1.0, prefab_key(B))],
        ..FuelPick::default()
    };
    let more = vec![
        AbilityUse {
            path: prefab_key(F),
            components: vec![FUEL_PICK_USE],
            slot_type: Some(1),
            kind: UseKind::FuelPick(pick),
            ..AbilityUse::default()
        },
        tier(A, 0.0),
        tier(B, 20.0),
    ];
    let (mut f, mut to_alice, _) = bare_picker_kit_with(more, prefabs, |content| {
        content.abilities = std::mem::take(&mut content.abilities).with_class_worn("bard", [T]);
    });
    let alice = SessionId(1);
    f.host
        .purchase_class(&mut f.store, alice, "knight")
        .unwrap();
    drain(&mut to_alice);
    let back = f.host.switch_class(&mut f.store, alice, 16).unwrap();
    let told = with_own(&back, drain(&mut to_alice));
    let instance = f.host.registry().instance(f.hub).unwrap();
    let held = |path: &str| {
        let on = instance.effects().on(libretrv_world::EntityId(41));
        on.map(|effect| (effect.prefab.clone(), effect.id))
            .find(|(prefab, _)| *prefab == prefab_key(path))
            .unwrap()
            .1
    };
    let (stance, stats) = (held(T), held(S));
    let added = |map| map_patches(&told, 41, map).0.into_iter().map(|(id, ..)| id);
    let added: Vec<u64> = added(0).chain(added(1)).collect();
    assert_eq!(added, [stance.0], "T told, S not");
    let sources = deltas(&told, 41, 0x0E).into_iter().flat_map(|body| {
        let view = ComponentView::parse_delta(0x0E, &body).unwrap();
        let entries = view.patch(0, 1).map(|patch| patch.entries);
        entries
            .unwrap_or_default()
            .into_iter()
            .map(|(_, change)| match change {
                Change::Replace(Val::Obj(entry)) => entry.get(0, 4).cloned(),
                _ => None,
            })
    });
    let source = Some(Val::I64(i64::try_from(stats.0).unwrap()));
    assert_eq!(sources.collect::<Vec<_>>(), [source.clone(), source]);
    let cooled = [(F, 4.0), (A, 4.0), (B, 20.0)].map(|(path, s)| (prefab_key(path), s));
    assert_eq!(cooldowns_started(&told, 41), cooled);
}
