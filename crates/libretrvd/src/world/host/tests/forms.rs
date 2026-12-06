//! Conveyance forms (`super::super::forms`, data/conveyance_forms.yaml): a mount whose ride puts
//! its rider in a form on foot with a launcher, its cooldown started at the mount.

use super::*;
use crate::world::content::SYNTHETIC_MARK;
use libretrv_content::tables::{
    AbilityUse, AbilityUses, DamageInfo, EffectDetail, Explosion, IDENTITY_COMPONENT, ItemCatalog,
    ItemDef, MOUNT_DATA_COMPONENT, MeleeShape, NO_RIDE_COMPONENT, POLYMORPH_COMPONENT, Polymorph,
    Prefab, PrefabRig, Prefabs, Projectile, SkinPart, Spawner, prefab_key,
};
use libretrv_entity::wires::TRANSFORM;
use libretrv_entity::{Change, ComponentView, UpdateView, Val};
use libretrv_world::EntityId;
use libretrv_world::conveyance_forms::ConveyanceForms;

const POLYMORPH: &str = "effects/zq_polymorph";
const LOOK: &str = "npc/zq/titan";
const NO_RIDE: &str = "abilities/zq/no_mount";
const LAUNCHER: &str = "abilities/zq/form_launcher";
const BULLET: &str = "abilities/zq/worldender";
const BLAST: &str = "abilities/zq/worldender_blast";
const TITAN_SKELETON: &str = "zq_titan.skeleton.gr2";
const TITAN_SET: &str = "zq_titan.gsf";
const TITAN_PART: &str = "C_P_zq_titan_body";

/// The made-up row: the synthetic builder's first mount, the Dreadnought's numbers, its launcher
/// standing in for the class's basic attack.
fn row() -> String {
    format!(
        "forms:
  - key: zq_walker
    mount: collections/mount/{SYNTHETIC_MARK}_1
    form:
      polymorph: {POLYMORPH}
      look_of: {LOOK}
      no_ride: {NO_RIDE}
    launcher:
      prefab: {LAUNCHER}
      slot_type: 17
      bullet: {BULLET}
      speed: 29
      gravity: -20
      lift: 1.73
      cooldown: 60
      bone: VFX_silo
      life: 4
    cooldown_at_mount: 60
"
    )
}

/// The prefabs the row names: the polymorph and the no-ride, the look it copies, the bullet and
/// its blast (the Worldender's: a sphere of 29, 999 times physical, no block broken).
fn prefabs() -> Vec<Prefab> {
    let effect = |path, component, detail| effect_prefab(path, vec![component], -1.0, detail);
    let part = SkinPart {
        model: TITAN_PART.to_owned(),
        attach_point: "AP_root".to_owned(),
        extra: String::new(),
        scale: 1.0,
        flag: true,
        priorities: Vec::new(),
    };
    let rig = PrefabRig {
        skeleton: TITAN_SKELETON.to_owned(),
        set: TITAN_SET.to_owned(),
        parts: vec![part],
        footsteps: Some(3),
    };
    let look = Prefab {
        path: prefab_key(LOOK),
        rig: Some(Box::new(rig)),
        ..Prefab::default()
    };
    let shell = DamageInfo {
        block_damage: 0,
        ..DamageInfo::DEFAULT
    };
    let bullet = Prefab {
        path: prefab_key(BULLET),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile {
            life: 10.0,
            hit: hit_of(shell),
            mask: 0x40F,
            impact_at_end: true,
            ..Projectile::default()
        })),
        spawner: Some(Box::new(Spawner {
            prefab: prefab_key(BLAST),
            ..Spawner::default()
        })),
        gravity: Some(0.0),
        ..Prefab::default()
    };
    let wipe = DamageInfo {
        damage_type: 0,
        factor: 999.0,
        knockback_factor: 4.0,
        block_damage: 0,
        ..DamageInfo::DEFAULT
    };
    let blast = Prefab {
        path: prefab_key(BLAST),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(Explosion {
            hit: hit_of(wipe),
            shape: Some(MeleeShape::Sphere { radius: 29.0 }),
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        })),
        ..Prefab::default()
    };
    vec![
        effect(
            POLYMORPH,
            POLYMORPH_COMPONENT,
            EffectDetail::Polymorph(Polymorph::default()),
        ),
        effect(NO_RIDE, NO_RIDE_COMPONENT, EffectDetail::Other),
        look,
        bullet,
        blast,
    ]
}

/// Alice (session 1, entity 41) and Bob in the hub, Alice's chosen mount the row's, her class's
/// basic attack (`basic`) the slot the launcher takes: the fixture, both outboxes and `basic`.
fn form_kit() -> (Fixture, OutboxReader, OutboxReader, String) {
    let (basic, _) = new_bar()[0].clone();
    // The class key the engine knows her by over the placeholder content.
    let mut probe = Fixture::new();
    let account = probe.account("Alice");
    probe.join(1, account, 41);
    let class = probe.host.engine_class_key(SessionId(1)).unwrap();
    let mut content = (*tables::placeholder()).clone();
    let held = content.prefabs.iter().cloned();
    content.prefabs = Prefabs::from_prefabs(held.chain(prefabs()));
    let basic_use = AbilityUse {
        slot_type: Some(17),
        ..engine_cast(&basic)
    };
    content.abilities = AbilityUses::from_uses([basic_use, zq_launcher(LAUNCHER)])
        .with_class(&class, [basic.as_str()])
        .with_readiness(&content.prefabs);
    let mount = ItemDef {
        components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
        ..ItemDef::new(&format!("collections/mount/{SYNTHETIC_MARK}_1"))
    };
    content.items = ItemCatalog::from_items(vec![mount]).into();
    let forms = ConveyanceForms::parse(&row()).unwrap();
    forms.apply(&mut content.abilities, &mut content.prefabs);
    content.forms = forms;
    let (f, to_alice, to_bob, _) = two_players(synthetic(), None, content);
    (f, to_alice, to_bob, basic)
}

/// Alice's look in `told`, from its one update of the 0x52: its set, its rig's skeleton and
/// parts, and its steps.
fn look(told: &[RawMessage]) -> (Option<Val>, Option<Val>, Vec<Val>, Option<Option<Val>>) {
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
    (set, rig.field(0), blueprints.collect(), steps)
}

/// The overrides of the bar item at `path` the bar's updates in `told` write whole.
fn bar_item(told: &[RawMessage], path: &str) -> Option<Vec<(u64, Vec<u8>)>> {
    let key = prefab_key(path);
    let bodies = deltas(told, 41, 0x194);
    let slots = bodies.iter().flat_map(|body| {
        let delta = ComponentView::parse_delta(0x194, body).unwrap();
        delta.patch(0, 0).unwrap().entries
    });
    slots.into_iter().find_map(|(_, change)| match change {
        Change::Update(Val::Obj(slot)) | Change::Replace(Val::Obj(slot)) => match slot.get(0, 0) {
            Some(Val::Prefab {
                path, overrides, ..
            }) if *path == key => Some(overrides.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// Each spawn of `path` in `told`: its place and velocity (0x2E f0 and f1).
fn spawned(told: &[RawMessage], path: &str) -> Vec<(Vec<f32>, Option<Val>)> {
    let key = prefab_key(path);
    let spawns = told
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
    let spawns = spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&key));
    spawns
        .map(|spawn| {
            let view = UpdateView::parse(&spawn.entity).unwrap();
            let transform = view.component(TRANSFORM).unwrap();
            let Some(Val::Floats(at)) = transform.field(0) else {
                panic!("a spawn with no place");
            };
            (at, transform.field(1))
        })
        .collect()
}

/// The Dreadnought Mk IV's behaviour, on a made-up row: the mount puts Alice in the form, the
/// no-ride and the launcher on her bar, its 60 s cooldown told before any shot; a begin at 30 s is
/// refused; at 61 s the bullet flies the high arc and its blast kills a mob 20 blocks from where it
/// lands, and the next shot waits 60 s; the mount again ends the form, and the next mount starts a
/// fresh 60 s.
#[test]
fn a_form_mount_walks_in_the_form_and_fires_its_launcher_after_the_cooldown_it_starts() {
    let (mut f, mut to_alice, mut to_bob, basic) = form_kit();
    let mut client = PickerClient::new(&f);
    let (ms, base) = (Duration::from_millis, client.base);
    let at = [f.spawn[0], f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0] - 40.0, at[1], at[2]]);
    f.host.think(&mut f.store, base);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let mount = |state| [Param::Uint(state), Param::Int(12)];
    let launcher_key = prefab_key(LAUNCHER);

    // The mount: the form and the no-ride on her, the polymorph's s1 f16 the look it copies and
    // the no-ride with no s1 f0; the look of the form; the launcher in the basic's slot with its
    // 0x222 and slot type over it; and the 60 s cooldown of op 1, before any shot.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let (added, _) = f1_patches(&told, 41);
    let field = |overrides: &[(u64, Vec<u8>)], wire, field| {
        let (_, body) = overrides.iter().find(|(own, _)| *own == wire)?;
        ComponentView::parse_delta(wire, body)
            .unwrap()
            .get(1, field)
    };
    let effects: Vec<_> = added.iter().map(|(_, path, _)| path.clone()).collect();
    assert_eq!(effects, [prefab_key(POLYMORPH), prefab_key(NO_RIDE)]);
    assert_eq!(
        field(&added[0].2, POLYMORPH_COMPONENT, 16),
        Some(Val::Str(prefab_key(LOOK)))
    );
    assert_eq!(field(&added[1].2, NO_RIDE_COMPONENT, 0), None);
    let str = |text: &str| Some(Val::Str(text.to_owned()));
    let formed = (
        str(TITAN_SET),
        str(TITAN_SKELETON),
        vec![Val::Str(TITAN_PART.into())],
        Some(Some(Val::Int(3))),
    );
    assert_eq!(look(&seen), formed);
    let overrides = bar_item(&told, LAUNCHER).expect("the launcher on her bar");
    let wires: Vec<u64> = overrides.iter().map(|(wire, _)| *wire).collect();
    assert!(wires.contains(&0x222) && wires.contains(&0x82), "{wires:?}");
    assert_eq!(
        field(&overrides, 0x222, 1),
        Some(Val::Str(prefab_key(BULLET)))
    );
    assert_eq!(field(&overrides, 0x222, 11), Some(Val::F32(1.73)));
    let bar = f.host.usable_bar(SessionId(1)).unwrap();
    assert!(bar.iter().all(|(held, _)| *held != prefab_key(&basic)));
    let gun = bar_id(&f, LAUNCHER);
    assert_eq!(cooldowns_started(&told, 41), [(launcher_key.clone(), 60.0)]);
    let body = &deltas(&told, 41, 0x112)[0];
    let patch = ComponentView::parse_delta(0x112, body)
        .unwrap()
        .named_patch(0, 2)
        .unwrap();
    let Change::Replace(Val::Obj(entry)) = &patch.entries[0].1 else {
        panic!("{patch:?}");
    };
    let entry: Vec<_> = (5..=8).map(|field| entry.get(0, field).cloned()).collect();
    let started = [Val::F64(60.0), Val::Int(0), Val::Int(1), Val::Bool(true)].map(Some);
    assert_eq!(entry, started);

    // At 30 s her begin waits in the queue past its deadline and is refused, and nothing flies.
    let origin = [at[0], at[1] + 1.5, at[2]];
    let fire = |f: &mut Fixture, client: &mut PickerClient, counter, late| {
        f.host.think(&mut f.store, base + ms(late));
        client.late = ms(late);
        client.begin(f, gun, counter, LAUNCHER);
        let shot = [Param::Vec3f(origin), Param::Vec3f([1.0, 0.0, 0.0])];
        let launcher = net_event::LAUNCHER_COMPONENT;
        client.rpc(f, "SetProjectileOrigin", launcher, gun, counter, &shot);
        f.host.think(&mut f.store, base + ms(late + 40));
    };
    fire(&mut f, &mut client, 1, 30_000);
    f.host.think(&mut f.store, base + ms(30_300));
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::cancel_interaction(41, 1)));
    assert!(spawned(&told, BULLET).is_empty());

    // At 61 s the bullet flies up at 60 degrees, 29 a second, and the next 60 s start.
    fire(&mut f, &mut client, 2, 61_000);
    let told = drain(&mut to_alice);
    assert!(!told.contains(&protocol::cancel_interaction(41, 2)));
    assert_eq!(cooldowns_started(&told, 41), [(launcher_key.clone(), 60.0)]);
    let [(from, Some(Val::Floats(velocity)))] = &spawned(&told, BULLET)[..] else {
        panic!("not one bullet: {:?}", spawned(&told, BULLET));
    };
    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
    let rise = velocity[1].atan2(velocity[0]).to_degrees();
    assert!(
        (speed - 29.0).abs() < 0.01 && (rise - 60.0).abs() < 0.5,
        "{velocity:?}"
    );
    // Where it comes down to the ground she stands on, a fae 20 blocks aside of it.
    let up = velocity[1];
    let fall = (up + (up * up + 40.0 * (from[1] - at[1])).sqrt()) / 20.0;
    let down = [from[0] + velocity[0] * fall, at[1], from[2]];
    let alice = f.host.members[&SessionId(1)].account;
    f.moved(1, [down[0], down[1], down[2] + 20.0]);
    let (fae, _) = f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    f.moved(1, at);
    let mut told = Vec::new();
    for step in 1..=150 {
        f.host.think(&mut f.store, base + ms(61_040 + step * 40));
        told.extend(drain(&mut to_alice));
        if !spawned(&told, BLAST).is_empty() {
            break;
        }
    }
    let [(blast, _)] = &spawned(&told, BLAST)[..] else {
        panic!("not one blast");
    };
    let instance = f.host.registry().instance(f.hub).unwrap();
    let fae_at = instance.mob(EntityId(fae)).unwrap().position;
    let apart = (0..3)
        .map(|k| (fae_at[k] - blast[k]).powi(2))
        .sum::<f32>()
        .sqrt();
    assert!(
        apart >= 19.0,
        "the fae {apart} blocks from the blast at {blast:?}"
    );
    f.host.think(&mut f.store, base + ms(64_000));
    told.extend(drain(&mut to_alice));
    let killed = told
        .iter()
        .filter_map(set_health)
        .any(|hit| hit == (fae, 0));
    assert!(killed && names(&told).iter().any(|name| name == "PlayDyingEffects"));
    // The next shot waits its 60 s.
    fire(&mut f, &mut client, 3, 64_500);
    f.host.think(&mut f.store, base + ms(64_800));
    let told = drain(&mut to_alice);
    assert!(told.contains(&protocol::cancel_interaction(41, 3)));
    assert!(spawned(&told, BULLET).is_empty());

    // The mount again, which the no-ride leaves on foot, ends the form: its effects off, the
    // class's look and basic back.
    drain(&mut to_alice);
    drain(&mut to_bob);
    client.late = ms(65_000);
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let (_, removed) = f1_patches(&told, 41);
    assert_eq!(removed.len(), 2);
    let stem = f.host.engine_class_key(SessionId(1)).unwrap();
    let class = format!("{SYNTHETIC_MARK}_{stem}_medium.skeleton.gr2");
    assert_eq!(look(&seen).1, str(&class));
    let bar = f.host.usable_bar(SessionId(1)).unwrap();
    assert!(bar.iter().all(|(held, _)| *held != launcher_key));
    bar_id(&f, &basic);
    assert!(f.host.members[&SessionId(1)].shape.is_none());
    // The next mount starts it again with a fresh 60 s.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let told = drain(&mut to_alice);
    assert_eq!(cooldowns_started(&told, 41), [(launcher_key, 60.0)]);
}
