//! Conveyance forms (`super::super::forms`, data/conveyance_forms.yaml): a mount whose ride puts
//! its rider in a form on foot with a throw on the left mouse button, its cooldown started at the
//! mount.

use super::*;
use crate::world::content::{Equippable, PlayerBuilder, SYNTHETIC_MARK};
use libretrv_content::tables::{
    AbilityUse, AbilityUses, DamageInfo, EffectDetail, Explosion, IDENTITY_COMPONENT, ItemCatalog,
    ItemDef, MOUNT_DATA_COMPONENT, MeleeShape, Modifier, MountMovement, NO_RIDE_COMPONENT,
    POLYMORPH_COMPONENT, Polymorph, Prefab, PrefabRig, Prefabs, Projectile, STAT_EFFECT_COMPONENT,
    SkinPart, Spawner, StatEffect, StepSounds, prefab_key,
};
use libretrv_entity::wires::TRANSFORM;
use libretrv_entity::{Change, ComponentView, EntityView, UpdateView, Val};
use libretrv_world::EntityId;
use libretrv_world::conveyance_forms::ConveyanceForms;

const POLYMORPH: &str = "effects/zq_polymorph";
const LOOK: &str = "npc/zq/titan";
const NO_RIDE: &str = "abilities/zq/no_mount";
const THROW: &str = "abilities/zq/form_bomb";
const BULLET: &str = "abilities/zq/worldender";
const BLAST: &str = "abilities/zq/worldender_blast";
/// The danger circle where the bullet will land.
const MARKER: &str = "abilities/zq/worldender_reticle";
/// The display-only effect that shows the throw's cooldown: a 30 s 0x110 with no modifiers,
/// which the row makes last 60.
const TIMER: &str = "abilities/zq/cooldown_timer";
/// Its icon over the prefab's.
const TIMER_ICON: &str = "ui/ability_icons/icon_zq_bomb.png";
/// The mount's name key, the timer's name.
const MOUNT_NAME: &str = "$prefabs_zq_walker_name";
const TITAN_SKELETON: &str = "zq_titan.skeleton.gr2";
const TITAN_SET: &str = "zq_titan.gsf";
const TITAN_PART: &str = "C_P_zq_titan_body";
/// The class's Ability2, which level 20 unlocks.
const ABILITY2: &str = "abilities/zq/ability2";
/// The titan's own jump and landing sounds (its 0xB8 f7 f3 and f4; no step name, f5).
const TITAN_SOUNDS: &str = "fts_hg_zq_titan";
/// The mount's ground speed, MovementSpeed set to 90 (the Mk IV's mecha's).
const MOUNT_SPEED: f32 = 90.0;
/// The row's ground speed over it (the owner's).
const FORM_SPEED: f32 = 65.0;
/// The throw's speed and gravity, the row's.
const SPEED: f32 = 29.0;
const GRAVITY: f32 = -20.0;
/// A bomb of the bag: a thrower its client predicts, which the engine runs, as the 99 bombs' is.
const BAG_BOMB: &str = "item/zq/bomb";
/// The shell any made-up thrower throws ([`zq_thrower`]).
const SHELL: &str = "abilities/zq/wearing_bullet";
/// The id of the mount's item that its begin names.
const MOUNT_ITEM: u64 = 9_001;
/// The banner's slot type (`PVPBanner`) and the reason the form hides it by
/// (`libretrv_content::tables::POLYMORPH_BANNER_HIDE`).
const BANNER: (u64, i64) = (33, 0x20);

/// The made-up row: the synthetic builder's first mount, the Dreadnought's numbers and marker, its
/// steps silent.
fn row() -> String {
    format!(
        "forms:
  - key: zq_walker
    mount: collections/mount/{SYNTHETIC_MARK}_1
    ground_speed: 65
    form:
      polymorph: {POLYMORPH}
      look_of: {LOOK}
      no_ride: {NO_RIDE}
      silent_steps: true
    throw:
      prefab: {THROW}
      bullet: {BULLET}
      speed: {SPEED}
      gravity: {GRAVITY}
      cooldown: 60
      marker: {MARKER}
      cooldown_shown:
        effect: {TIMER}
        icon: {TIMER_ICON}
    cooldown_at_mount: 60
"
    )
}

/// The prefabs the row names: the polymorph and the no-ride, the look it copies (no throw bone:
/// its rider throws from its feet), the bullet and
/// its blast (the Worldender's: a sphere of 29, 999 times physical, no block broken), and the
/// marker, which neither flies nor ends of itself (the titan's reticle).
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
        step_sounds: Some(Box::new(StepSounds {
            jump: TITAN_SOUNDS.to_owned(),
            land: TITAN_SOUNDS.to_owned(),
            steps: String::new(),
        })),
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
    let marker = Prefab {
        path: prefab_key(MARKER),
        components: vec![0x2E],
        ..Prefab::default()
    };
    let shows = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let timer = effect_prefab(TIMER, vec![STAT_EFFECT_COMPONENT], 30.0, shows);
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
        marker,
        timer,
    ]
}

/// Alice (session 1, entity 41, level 1) and Bob in the hub, Alice's chosen mount the row's
/// ([`MOUNT_SPEED`] on the ground), her class's basic attack at BasicAbility and its Ability2
/// ([`ABILITY2`], locked): the fixture and both outboxes.
fn form_kit() -> (Fixture, OutboxReader, OutboxReader) {
    let (basic, _) = new_bar()[0].clone();
    // The class key the engine knows her by over the placeholder content.
    let mut probe = Fixture::new();
    let account = probe.account("Alice");
    probe.join(1, account, 41);
    let class = probe.host.engine_class_key(SessionId(1)).unwrap();
    let mut content = (*tables::placeholder()).clone();
    let held = content.prefabs.iter().cloned();
    content.prefabs = Prefabs::from_prefabs(held.chain(prefabs()).chain([wearing_bullet()]));
    let basic_use = AbilityUse {
        slot_type: Some(17),
        ..engine_cast(&basic)
    };
    let ability2_use = AbilityUse {
        slot_type: Some(3),
        ..engine_cast(ABILITY2)
    };
    let uses = [
        basic_use,
        ability2_use,
        zq_thrower(THROW, true),
        zq_thrower(BAG_BOMB, true),
    ];
    content.abilities = AbilityUses::from_uses(uses)
        .with_class(&class, [basic.as_str(), ABILITY2])
        .with_readiness(&content.prefabs);
    let ground = Modifier {
        stat: 8,
        op: 2,
        amount: MOUNT_SPEED,
        label: "ground_movespeed".to_owned(),
        flags: 51,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let mount = ItemDef {
        components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
        conveyance_kinds: vec![0],
        movement: vec![MountMovement {
            kind: 0,
            modifiers: vec![ground],
        }],
        name_key: MOUNT_NAME.to_owned(),
        ..ItemDef::new(&format!("collections/mount/{SYNTHETIC_MARK}_1"))
    };
    let bomb = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(BAG_BOMB)
    };
    content.items = ItemCatalog::from_items(vec![mount, bomb]).into();
    let forms = ConveyanceForms::parse(&row()).unwrap();
    forms.apply(&mut content.abilities, &mut content.prefabs);
    // The titan's skeleton has no AP_flag, as the Dreadnought's has none (its load reads it,
    // `ConveyanceForms::hide_banners`, checked over the install).
    let polymorph = (content.prefabs.get_mut(POLYMORPH))
        .and_then(|prefab| Some(&mut prefab.effect.as_mut()?.detail));
    let Some(EffectDetail::Polymorph(form)) = polymorph else {
        panic!("no polymorph");
    };
    form.banner_hidden = true;
    let feet = libretrv_content::tables::ThrowPoint {
        rest: [0.0; 3],
        release: [0.0; 3],
    };
    content.throw_points.insert_look(&prefab_key(LOOK), feet);
    let ability2 = Equippable {
        path: ABILITY2.to_owned(),
        slot_type: Some(3),
    };
    let players = PlayerBuilder::synthetic().with_class_ability(20, ability2);
    content.forms = forms;
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let (f, to_alice, to_bob, _) = two_players(entry, None, content);
    (f, to_alice, to_bob)
}

/// Alice's head and steps in `told`'s update of her look: 0xDC f4, whether no head is drawn, and
/// 0xB8 f0 with f7's f3, f4 and f5, the names of her jumps, landings and steps.
fn head_and_steps(told: &[RawMessage]) -> (Option<Val>, Option<Val>, Vec<Option<Val>>) {
    let looks: Vec<_> = (told.iter())
        .filter(|message| {
            wire::WorldEntityUpdate::from_raw(message)
                .is_ok_and(|update| update.entity_or_container_id == 41)
        })
        .map(update_components)
        .filter(|parts| parts.iter().any(|(wire, _)| *wire == 0x52))
        .collect();
    assert_eq!(looks.len(), 1, "one update of the look");
    let body = |wire| &looks[0].iter().find(|(own, _)| *own == wire).unwrap().1;
    let head = ComponentView::parse_delta(0xdc, body(0xdc))
        .unwrap()
        .field(4);
    let steps = ComponentView::parse_delta(0xb8, body(0xb8)).unwrap();
    let sounds = match steps.field(7) {
        Some(Val::Obj(sounds)) => (3..=5).map(|f| sounds.get(0, f).cloned()).collect(),
        other => panic!("no step sounds: {other:?}"),
    };
    (head, steps.field(0), sounds)
}

/// The 0xA2 f6 updates of Alice's own in `told`, each its four conveyance kinds' bar reasons.
fn bars(told: &[RawMessage]) -> Vec<Vec<Val>> {
    let bodies = deltas(told, 41, 0xa2);
    let patches =
        (bodies.iter()).filter_map(|body| ComponentView::parse_delta(0xa2, body).ok()?.patch(0, 6));
    let reasons = patches.map(|patch| {
        let reasons = (patch.entries.into_iter()).map(|(_, change)| match change {
            Change::Update(reason) | Change::Replace(reason) => reason,
        });
        reasons.collect()
    });
    reasons.collect()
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

/// A bar item: its slot, its id and its overrides.
type BarItem = (i64, i64, Vec<(u64, Vec<u8>)>);

/// The bar item at `path` that the bar's updates in `told` write whole.
fn bar_item(told: &[RawMessage], path: &str) -> Option<BarItem> {
    let key = prefab_key(path);
    let bodies = deltas(told, 41, 0x194);
    let slots = bodies.iter().flat_map(|body| {
        let delta = ComponentView::parse_delta(0x194, body).unwrap();
        delta.patch(0, 0).unwrap().entries
    });
    slots.into_iter().find_map(|(slot, change)| match change {
        Change::Update(Val::Obj(held)) | Change::Replace(Val::Obj(held)) => match held.get(0, 0) {
            Some(Val::Prefab {
                path,
                id,
                overrides,
            }) if *path == key => Some((i64::try_from(slot).ok()?, *id, overrides.clone())),
            _ => None,
        },
        _ => None,
    })
}

/// The bar slots the bar's updates in `told` change.
fn bar_slots(told: &[RawMessage]) -> Vec<u64> {
    let bodies = deltas(told, 41, 0x194);
    let patches = bodies.iter().filter_map(|body| {
        let patch = ComponentView::parse_delta(0x194, body).ok()?.patch(0, 0)?;
        Some(
            patch
                .entries
                .into_iter()
                .map(|(slot, _)| slot)
                .chain(patch.removed),
        )
    });
    patches.flatten().collect()
}

/// The bindings 0x84 f0 the updates in `told` change, each slot type with its global slot.
fn bindings(told: &[RawMessage]) -> Vec<(u64, Val)> {
    let bodies = deltas(told, 41, 0x84);
    let patches = bodies.iter().filter_map(|body| {
        let patch = ComponentView::parse_delta(0x84, body).ok()?.patch(0, 0)?;
        Some(patch.entries.into_iter().map(|(t, change)| match change {
            Change::Update(global) | Change::Replace(global) => (t, global),
        }))
    });
    patches.flatten().collect()
}

/// Each spawn of `path` in `told`: its place and velocity (0x2E f0 and f1).
fn spawned(told: &[RawMessage], path: &str) -> Vec<(Vec<f32>, Option<Val>)> {
    spawns(told, path)
        .into_iter()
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

/// Each spawn of `path` in `told`.
fn spawns(told: &[RawMessage], path: &str) -> Vec<wire::WorldSpawnEntity> {
    let key = prefab_key(path);
    let spawns = told
        .iter()
        .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
    spawns
        .filter(|spawn| spawn.asset_path.as_deref() == Some(&key))
        .collect()
}

/// One step's field `field` of the component `wire` in `overrides`, in its s1.
fn s1_field(overrides: &[(u64, Vec<u8>)], wire: u64, field: u64) -> Option<Val> {
    let (_, body) = overrides.iter().find(|(own, _)| *own == wire)?;
    ComponentView::parse_delta(wire, body)
        .unwrap()
        .get(1, field)
}

/// [`form_kit`] with Alice standing still at the hub's spawn and Bob 40 blocks off, all told so
/// far drained,
/// then Alice mounted into the form: the fixture, her client, both outboxes, what the mount told
/// her and Bob, the throw's bar slot and id, and where she stands.
struct Mounted {
    f: Fixture,
    client: PickerClient,
    to_alice: OutboxReader,
    to_bob: OutboxReader,
    told: Vec<RawMessage>,
    seen: Vec<RawMessage>,
    slot: i64,
    gun: u64,
    at: [f32; 3],
}

fn mounted() -> Mounted {
    let (mut f, mut to_alice, mut to_bob) = form_kit();
    let client = PickerClient::new(&f);
    let at = [f.spawn[0], f.spawn[1], f.spawn[2]];
    f.moved_at(1, at, [0.0; 3]);
    f.moved(2, [at[0] - 40.0, at[1], at[2]]);
    f.host.think(&mut f.store, client.base);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let mut kit = Mounted {
        f,
        client,
        to_alice,
        to_bob,
        told: Vec::new(),
        seen: Vec::new(),
        slot: 0,
        gun: 0,
        at,
    };
    kit.mount(1);
    let (slot, gun, _) = bar_item(&kit.told, THROW).expect("the throw on her bar");
    (kit.slot, kit.gun) = (slot, u64::try_from(gun).unwrap());
    kit
}

impl Mounted {
    /// Her client's `SetClientMounted (state)`, what it told her and Bob kept.
    fn mount(&mut self, state: u64) {
        let params = [Param::Uint(state), Param::Int(12)];
        (self.client).answer(&mut self.f, net_event::SET_CLIENT_MOUNTED, &params);
        self.told = drain(&mut self.to_alice);
        self.seen = drain(&mut self.to_bob);
    }

    /// Her left mouse button `late` ms on: the begin of the throw by `counter`, its release along
    /// `aim`, and the tick 40 ms on; what it told her and Bob kept.
    fn throw(&mut self, counter: i64, late: u64, aim: [f32; 3]) {
        let (f, base, ms) = (&mut self.f, self.client.base, Duration::from_millis);
        f.host.think(&mut f.store, base + ms(late));
        self.client.late = ms(late);
        self.client.begin(f, self.gun, counter, THROW);
        let aim = [Param::Vec3f(aim)];
        (self.client).rpc(f, "SetAimDirectionAndFire", 57, self.gun, counter, &aim);
        f.host.think(&mut f.store, base + ms(late + 40));
        // A begin the cooldown holds waits in the queue to its deadline.
        f.host.think(&mut f.store, base + ms(late + 300));
        self.told = drain(&mut self.to_alice);
        self.seen = drain(&mut self.to_bob);
    }

    /// Her left mouse button `late` ms on, aimed level along +x ([`Mounted::throw`]).
    fn fire(&mut self, counter: i64, late: u64) {
        self.throw(counter, late, [1.0, 0.0, 0.0]);
    }

    /// The ticks every 40 ms from `from` ms on until `told` and `seen` hold the blast, at most
    /// 6 s: what they told her and Bob, the blast's spawn included.
    fn until_blast(&mut self, from: u64) {
        let (f, base, ms) = (&mut self.f, self.client.base, Duration::from_millis);
        for step in 1..=150 {
            f.host.think(&mut f.store, base + ms(from + step * 40));
            self.told.extend(drain(&mut self.to_alice));
            self.seen.extend(drain(&mut self.to_bob));
            if !spawned(&self.told, BLAST).is_empty() {
                break;
            }
        }
    }
}

/// The form's throw goes on Alice's bar as a ridden conveyance's launcher does, in a slot of its
/// own with the row's 0x72 (unpredicted) and BasicAbility (17) in 0x82 over it, and 0x84 binds 17,
/// the left mouse button, to it rather than to her basic attack; her class's items keep their
/// slots, keys and locks, so no visible ability changes. At the form's end the slot empties and 17
/// goes back to the basic.
#[test]
fn the_form_s_throw_takes_the_left_button_and_leaves_the_class_bar_as_it_is() {
    let (mut f, mut to_alice, _to_bob) = form_kit();
    let bar_before = f.host.ability_bar(SessionId(1)).unwrap();
    let usable_before = f.host.usable_bar(SessionId(1)).unwrap();
    drain(&mut to_alice);
    let mut client = PickerClient::new(&f);
    let mount = |state| [Param::Uint(state), Param::Int(12)];

    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let told = drain(&mut to_alice);
    let (slot, _, overrides) = bar_item(&told, THROW).expect("the throw on her bar");
    let wires: Vec<u64> = overrides.iter().map(|(wire, _)| *wire).collect();
    assert!(wires.contains(&0x72) && !wires.contains(&0x68), "{wires:?}");
    let (_, body) = overrides.iter().find(|(wire, _)| *wire == 0x82).unwrap();
    let equip = ComponentView::parse_delta(0x82, body).unwrap();
    assert_eq!(equip.field(0), Some(Val::Int(17)));
    let throw = [0, 1, 2, 12, 16].map(|field| s1_field(&overrides, 0x72, field));
    let row = [
        Val::Str(prefab_key(BULLET)),
        Val::F32(SPEED),
        Val::F32(GRAVITY),
        Val::Bool(false),
        Val::F64(60.0),
    ];
    assert_eq!(throw, row.map(Some));
    // One slot changes, the throw's, and the left button is bound to it.
    assert_eq!(bar_slots(&told), [u64::try_from(slot).unwrap()]);
    assert_eq!(bindings(&told), [(17, Val::Int(400 + slot))]);
    assert_eq!(f.host.ability_bar(SessionId(1)).unwrap(), bar_before);
    assert_eq!(f.host.usable_bar(SessionId(1)).unwrap(), usable_before);
    assert_eq!(cooldowns_started(&told, 41), [(prefab_key(THROW), 60.0)]);

    // The way out: the slot empties and the left button is the basic's (slot 0) again.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    let told = drain(&mut to_alice);
    assert!(f.host.members[&SessionId(1)].shape.is_none());
    assert!(bar_item(&told, THROW).is_none());
    assert_eq!(bar_slots(&told), [u64::try_from(slot).unwrap()]);
    assert_eq!(bindings(&told), [(17, Val::Int(400))]);
    assert_eq!(f.host.ability_bar(SessionId(1)).unwrap(), bar_before);
}

/// The Dreadnought Mk IV's throw, on a made-up row: the mount puts Alice in the form, its look
/// told to Bob, its 60 s cooldown of op 1 told before any throw; her left button's begin at 30 s
/// is refused; at 61 s the bullet leaves her feet along her aim lifted as her client's arc, and
/// its blast kills a mob 20 blocks from where it lands.
#[test]
fn a_form_mount_walks_in_the_form_and_throws_after_the_cooldown_it_starts() {
    let mut kit = mounted();
    let at = kit.at;
    let (added, _) = f1_patches(&kit.told, 41);
    let effects: Vec<_> = added.iter().map(|(_, path, _)| path.clone()).collect();
    let worn = [POLYMORPH, NO_RIDE, TIMER].map(prefab_key);
    assert_eq!(effects, worn);
    assert_eq!(
        s1_field(&added[0].2, POLYMORPH_COMPONENT, 16),
        Some(Val::Str(prefab_key(LOOK)))
    );
    assert_eq!(s1_field(&added[1].2, NO_RIDE_COMPONENT, 0), None);
    let str = |text: &str| Some(Val::Str(text.to_owned()));
    let formed = (
        str(TITAN_SET),
        str(TITAN_SKELETON),
        vec![Val::Str(TITAN_PART.into())],
        Some(Some(Val::Int(0))),
    );
    assert_eq!(look(&kit.seen), formed);
    let body = &deltas(&kit.told, 41, 0x112)[0];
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
    kit.fire(1, 30_000);
    assert!(kit.told.contains(&protocol::cancel_interaction(41, 1)));
    assert!(spawned(&kit.told, BULLET).is_empty());

    // At 61 s the bullet leaves her feet up at atan 0.4 (her client's lift), 29 a second, and
    // the next 60 s start.
    kit.fire(2, 61_000);
    assert_eq!(
        cooldowns_started(&kit.told, 41),
        [(prefab_key(THROW), 60.0)]
    );
    let [(from, Some(Val::Floats(velocity)))] = &spawned(&kit.told, BULLET)[..] else {
        panic!("not one bullet: {:?}", spawned(&kit.told, BULLET));
    };
    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
    let rise = velocity[1].atan2(velocity[0]);
    assert!(
        (speed - SPEED).abs() < 0.01 && (rise - 0.4f32.atan()).abs() < 0.01,
        "{velocity:?}"
    );
    assert!((0..3).all(|k| (from[k] - at[k]).abs() < 0.01), "{from:?}");
    // Where it comes down to the ground she stands on, a fae 20 blocks aside of it.
    let up = velocity[1];
    let fall = (up + (up * up + 40.0 * (from[1] - at[1])).sqrt()) / 20.0;
    let down = [from[0] + velocity[0] * fall, at[1], from[2]];
    let alice = kit.f.host.members[&SessionId(1)].account;
    kit.f.moved(1, [down[0], down[1], down[2] + 20.0]);
    let (fae, _) = kit
        .f
        .host
        .spawn_objects(alice, mob("fae"), 1, ROLE)
        .unwrap()
        .entities[0];
    kit.f.moved(1, at);
    kit.until_blast(61_300);
    let [(blast, _)] = &spawned(&kit.told, BLAST)[..] else {
        panic!("not one blast");
    };
    let instance = kit.f.host.registry().instance(kit.f.hub).unwrap();
    let fae_at = instance.mob(EntityId(fae)).unwrap().position;
    let apart = (0..3)
        .map(|k| (fae_at[k] - blast[k]).powi(2))
        .sum::<f32>()
        .sqrt();
    assert!(
        apart >= 19.0,
        "the fae {apart} blocks from the blast at {blast:?}"
    );
    let base = kit.client.base;
    kit.f
        .host
        .think(&mut kit.f.store, base + Duration::from_secs(64));
    let told = [kit.told.clone(), drain(&mut kit.to_alice)].concat();
    let killed = told
        .iter()
        .filter_map(set_health)
        .any(|hit| hit == (fae, 0));
    assert!(killed && names(&told).iter().any(|name| name == "PlayDyingEffects"));
}

/// The throw is not single use: each throw ends the client's use by a cancel to Alice alone,
/// whose client otherwise waits for a key its look never plays, so the button begins it again; a
/// begin within the 60 s is refused and throws nothing, and the next one 60 s on throws again.
#[test]
fn the_form_s_throw_goes_again_every_60_s_and_is_refused_in_between() {
    let mut kit = mounted();
    let mut shots = Vec::new();
    for (counter, late) in [
        (1, 61_000),
        (2, 90_000),
        (3, 121_500),
        (4, 150_000),
        (5, 182_000),
    ] {
        kit.fire(counter, late);
        let cancelled = kit
            .told
            .contains(&protocol::cancel_interaction(41, counter));
        let fired = spawned(&kit.told, BULLET).len();
        // The others are told nothing of her use's cancel.
        assert!(
            !kit.seen
                .contains(&protocol::cancel_interaction(41, counter))
        );
        shots.push((late, fired, cancelled));
    }
    let fired_at = [61_000, 121_500, 182_000];
    let expected: Vec<_> = [61_000, 90_000, 121_500, 150_000, 182_000]
        .map(|late| (late, usize::from(fired_at.contains(&late)), true))
        .into();
    assert_eq!(shots, expected);
}

/// The bullet as Alice and Bob are told of it (item a): her client predicted nothing (the row's
/// f12 false), so her copy leaves out fields 6 and 7 and her client builds it as anyone's, and
/// the throw draws nothing; Bob's names her as any player's bullet does. Both carry the same rotation, its nose (+z) turned onto
/// its velocity, yaw and pitch, and 0xAE f14, with which the client turns it so at each step of
/// its flight (FACT `FUN_140786630`), so no move update is told.
#[test]
fn the_form_s_bullet_faces_its_flight_and_is_told_to_its_shooter_as_anyone_s() {
    let mut kit = mounted();
    kit.throw(1, 61_000, [0.6, -0.2, -0.8]);
    let [mine] = &spawns(&kit.told, BULLET)[..] else {
        panic!("not one bullet");
    };
    let [theirs] = &spawns(&kit.seen, BULLET)[..] else {
        panic!("Bob sees not one bullet");
    };
    assert_eq!((mine.owner_entity_id, mine.unknown_7), (None, None));
    // The throw drew nothing of her generator, as her client drew nothing.
    assert_eq!(
        (theirs.owner_entity_id, theirs.unknown_7),
        (Some(41), Some(0))
    );
    assert_eq!(
        (mine.entity_id, &mine.entity),
        (theirs.entity_id, &theirs.entity)
    );
    let view = UpdateView::parse(&mine.entity).unwrap();
    let transform = view.component(TRANSFORM).unwrap();
    let (Some(Val::Floats(velocity)), Some(Val::Floats(q))) =
        (transform.field(1), transform.field(6))
    else {
        panic!("no velocity or rotation");
    };
    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
    // +z turned by q: z + w t + q × t, t = 2 q × z.
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let (axis, z) = ([q[0], q[1], q[2]], [0.0, 0.0, 1.0]);
    let t = cross(axis, z).map(|k| 2.0 * k);
    let turn = cross(axis, t);
    let nose: Vec<f32> = (0..3).map(|k| z[k] + q[3] * t[k] + turn[k]).collect();
    let way: Vec<f32> = velocity.iter().map(|v| v / speed).collect();
    assert!(
        (0..3).all(|k| (nose[k] - way[k]).abs() < 1e-3) && way[1] > 0.0,
        "{nose:?} {way:?}"
    );
    let faces = view.component(0xae).unwrap().field(14);
    assert_eq!(faces, Some(Val::Bool(true)));
}

/// Where the bomb lands (items b and c): Alice's client draws the throw's arc from her feet at
/// the row's speed along her aim lifted by 0.4 of up, under the row's gravity (FACT
/// `FUN_14029e0a0`, `FUN_1407aa350`), so the aim that draws an arc down to the ground 10, 25 and
/// 40 blocks out lands the blast in that cell, give or take a block, and the danger circle stands
/// in it, one block over, for her and for Bob, until it goes before the blast.
#[test]
fn the_form_s_throw_lands_where_its_drawn_arc_does_with_its_danger_circle() {
    let mut kit = mounted();
    let at = kit.at;
    let g = -GRAVITY;
    // The launch angle of the lower arc to `reach` on level ground, and the aim it is lifted from.
    let aim_for = |reach: f32| {
        let launch = (reach * g / (SPEED * SPEED)).asin() / 2.0;
        let aim = launch - 0.4f32.atan();
        [aim.cos(), aim.sin(), 0.0]
    };
    for (n, reach) in [10.0f32, 25.0, 40.0].into_iter().enumerate() {
        let counter = n as i64 + 1;
        let late = 61_000 + 61_000 * n as u64;
        kit.throw(counter, late, aim_for(reach));
        let marks = (spawns(&kit.told, MARKER), spawns(&kit.seen, MARKER));
        let ([mark], [seen_mark]) = (&marks.0[..], &marks.1[..]) else {
            panic!("not one marker each at {reach}: {marks:?}");
        };
        let id = mark.entity_id.unwrap();
        assert_eq!(seen_mark.entity_id, Some(id));
        let [(circle, _)] = &spawned(&kit.told, MARKER)[..] else {
            panic!("no marker place");
        };
        kit.until_blast(late + 300);
        let [(blast, _)] = &spawned(&kit.told, BLAST)[..] else {
            panic!("not one blast at {reach}");
        };
        let off = ((blast[0] - at[0] - reach).abs(), (blast[2] - at[2]).abs());
        assert!(off.0 <= 1.0 && off.1 <= 1.0, "{reach}: blast at {blast:?}");
        let cell = |p: &[f32]| [p[0].floor(), p[2].floor()];
        assert_eq!(cell(circle), cell(blast), "{circle:?} {blast:?}");
        assert!(
            (circle[1] - blast[1] - 1.0).abs() < 0.1,
            "{circle:?} {blast:?}"
        );
        // Gone, for both, before the blast is born.
        for told in [&kit.told, &kit.seen] {
            let ended = told.iter().position(|m| {
                m.type_id == wire::WorldEntityPosition::TYPE_ID
                    && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(id))
            });
            let blasted = told.iter().position(|m| {
                wire::WorldSpawnEntity::from_raw(m)
                    .is_ok_and(|spawn| spawn.asset_path.as_deref() == Some(&prefab_key(BLAST)))
            });
            assert!(ended.is_some() && ended < blasted, "{ended:?} {blasted:?}");
        }
    }
}

/// The left button shows no cooldown, so an effect does: at the mount Alice wears the row's timer
/// for the 60 s, its add carrying 60 (over the prefab's 30), the icon and the mount's name; it goes
/// as the nuke is ready, comes back for the 60 s after a throw, and goes at the form's end.
#[test]
fn the_form_shows_its_throw_s_cooldown_as_an_effect_until_it_is_ready() {
    let mut kit = mounted();
    let (base, ms) = (kit.client.base, Duration::from_millis);
    let timers = |told: &[RawMessage]| {
        let (added, removed) = f1_patches(told, 41);
        let added: Vec<_> = added
            .into_iter()
            .filter(|(_, path, _)| *path == prefab_key(TIMER))
            .collect();
        (added, removed)
    };
    let shown = |overrides: &[(u64, Vec<u8>)]| {
        let (_, body) = (overrides.iter())
            .find(|(wire, _)| *wire == STAT_EFFECT_COMPONENT)
            .unwrap();
        let base = ComponentView::parse_delta(STAT_EFFECT_COMPONENT, body).unwrap();
        [4, 16, 23].map(|field| base.get(0, field))
    };
    let expected = [
        Some(Val::F32(60.0)),
        Some(Val::Str(TIMER_ICON.to_owned())),
        Some(Val::Str(MOUNT_NAME.to_owned())),
    ];
    // The mount: on for the 60 s.
    let (added, _) = timers(&kit.told);
    let [(first, _, overrides)] = &added[..] else {
        panic!("not one timer at the mount: {added:?}");
    };
    assert_eq!(shown(overrides), expected);
    let think = |kit: &mut Mounted, late: u64| {
        kit.f.host.think(&mut kit.f.store, base + ms(late));
        drain(&mut kit.to_alice)
    };
    // Ready: it goes at the 60 s, not before.
    assert!(!timers(&think(&mut kit, 59_000)).1.contains(first));
    assert!(timers(&think(&mut kit, 60_900)).1.contains(first));
    // A shot: on again for its 60 s, gone as it is ready again.
    kit.fire(1, 61_000);
    let (added, _) = timers(&kit.told);
    let [(second, _, overrides)] = &added[..] else {
        panic!("not one timer at the shot: {added:?}");
    };
    assert_eq!(shown(overrides), expected);
    assert!(!timers(&think(&mut kit, 120_500)).1.contains(second));
    assert!(timers(&think(&mut kit, 121_500)).1.contains(second));
    // The end: the next shot's timer goes with the form.
    kit.fire(2, 122_000);
    let (added, _) = timers(&kit.told);
    let [(third, ..)] = &added[..] else {
        panic!("not one timer at the second shot: {added:?}");
    };
    kit.mount(0);
    kit.mount(1);
    let mut told = kit.told.clone();
    kit.mount(0);
    told.extend(kit.told.clone());
    assert!(kit.f.host.members[&SessionId(1)].shape.is_none());
    assert!(timers(&told).1.contains(third));
}

/// The form on its rider and the way out of it (bugs 2, 3 and 5 and the steps of the owner's
/// second ride): no head drawn and silent steps, the titan's own jumps and landings, to Alice and
/// to Bob; her client taken off its mount by the bar, which lifts at its word, so that her mount
/// key works; that key's mount barred off again, and at the client's word the form ends on foot,
/// the head and the steps given back. The next mount starts it again.
#[test]
fn the_form_hides_the_head_silences_its_steps_and_ends_on_foot_at_the_mount_key() {
    let (mut f, mut to_alice, mut to_bob) = form_kit();
    let mut client = PickerClient::new(&f);
    let mount = |state| [Param::Uint(state), Param::Int(12)];
    let named = |name: &str| Some(Val::Str(name.to_owned()));
    let (barred, free) = (vec![Val::Int(2); 4], vec![Val::Int(0); 4]);

    // The mount: no head, steps of kind 0 with no name, the titan's jump and landing, on both
    // sides; the bar on her own.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let formed = (
        Some(Val::Bool(true)),
        Some(Val::Int(0)),
        vec![named(TITAN_SOUNDS), named(TITAN_SOUNDS), named("")],
    );
    assert_eq!(head_and_steps(&told), formed);
    assert_eq!(head_and_steps(&seen), formed);
    assert_eq!(bars(&told), std::slice::from_ref(&barred));

    // Her client's tick takes her off the mount and says so: the bar lifts, the form holds.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    assert_eq!(bars(&drain(&mut to_alice)), std::slice::from_ref(&free));
    assert!(f.host.members[&SessionId(1)].shape.is_some());

    // Her mount key: the client mounts and says so, and the bar takes it off again.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    assert_eq!(bars(&drain(&mut to_alice)), [barred]);
    assert!(f.host.members[&SessionId(1)].shape.is_some());

    // Off again: the form ends, its effects off, the head and the steps back, the bar lifted.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let (_, removed) = f1_patches(&told, 41);
    // The polymorph, the no-ride and the cooldown's timer.
    assert_eq!(removed.len(), 3);
    let back = (
        Some(Val::Bool(false)),
        Some(Val::Int(1)),
        vec![named(""); 3],
    );
    assert_eq!(head_and_steps(&told), back);
    assert_eq!(head_and_steps(&seen), back);
    assert_eq!(bars(&told), [free]);
    assert!(f.host.members[&SessionId(1)].shape.is_none());
    // The next mount starts it again, with a fresh 60 s.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let told = drain(&mut to_alice);
    assert_eq!(cooldowns_started(&told, 41), [(prefab_key(THROW), 60.0)]);
}

/// A class switch in the form (bug 4): the form's end, its effects off and its bar lifted, reaches
/// Alice before the switch's reply, `OnClassChangeComplete`, and the switch's own update after
/// it, all in her world outbox in that order.
#[test]
fn a_class_switch_in_the_form_is_answered_after_the_form_s_end() {
    let (mut f, mut to_alice, _to_bob) = form_kit();
    let mut client = PickerClient::new(&f);
    let mount = [Param::Uint(1), Param::Int(12)];
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount);
    drain(&mut to_alice);

    let switch = f.host.set_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(switch.changed);
    let told = drain(&mut to_alice);
    let reply = names(&told)
        .iter()
        .position(|name| name == net_event::ON_CLASS_CHANGE_COMPLETE)
        .expect("the switch's reply");
    let (before, after) = told.split_at(reply);
    let (_, removed) = f1_patches(before, 41);
    assert_eq!(removed.len(), 3, "the form's effects end before the reply");
    assert_eq!(bars(before), [vec![Val::Int(0); 4]]);
    assert!(f.host.members[&SessionId(1)].shape.is_none());
    assert!(after.contains(&switch.own_update().expect("the switch's own update")));
}

/// The stat modifiers `told` adds to Alice's 0x0E f1 (stat, operation, amount and label) and the
/// keys it removes.
fn stat_changes(told: &[RawMessage]) -> (Vec<[Val; 4]>, Vec<u64>) {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for body in deltas(told, 41, 0x0e) {
        let Some(patch) = ComponentView::parse_delta(0x0e, &body).unwrap().patch(0, 1) else {
            continue;
        };
        removed.extend(patch.removed);
        for (_, change) in patch.entries {
            let (Change::Update(Val::Obj(entry)) | Change::Replace(Val::Obj(entry))) = change
            else {
                continue;
            };
            let field = |n| entry.get(0, n).cloned().unwrap_or(Val::Int(0));
            added.push([field(0), field(1), field(2), field(3)]);
        }
    }
    (added, removed)
}

/// The form moves at the row's ground speed (item d): the mount's Set MovementSpeed
/// `ground_movespeed` at the row's 65 over its 90 goes into Alice's own 0x0E f1 at the mount,
/// holds after her client's tick takes her off the mount, and goes at the form's end.
#[test]
fn the_form_moves_at_its_row_s_ground_speed_until_it_ends() {
    let (mut f, mut to_alice, _to_bob) = form_kit();
    let mut client = PickerClient::new(&f);
    let mount = |state| [Param::Uint(state), Param::Int(12)];
    let speed = |f: &Fixture| f.host.registry().stats(SessionId(1)).unwrap().value(8);
    let on_foot = speed(&f);
    assert!((on_foot - FORM_SPEED).abs() > 1.0, "{on_foot}");

    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    let (added, _) = stat_changes(&drain(&mut to_alice));
    let ground = [
        Val::Int(8),
        Val::Int(2),
        Val::F32(FORM_SPEED),
        Val::Str("ground_movespeed".into()),
    ];
    assert_eq!(added, [ground]);
    // Off the mount, in the form: still the form's speed.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    drain(&mut to_alice);
    assert_eq!(speed(&f), FORM_SPEED);

    // The way out: the speed goes with the form.
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(1));
    client.answer(&mut f, net_event::SET_CLIENT_MOUNTED, &mount(0));
    let (added, removed) = stat_changes(&drain(&mut to_alice));
    assert!(f.host.members[&SessionId(1)].shape.is_none());
    assert!(
        added.is_empty() && removed.len() == 1,
        "{added:?} {removed:?}"
    );
    assert_eq!(speed(&f), on_foot);
}

/// A press of the mount key as the real client sends it in one frame (OBSERVED, R0 rig run
/// 2026-12-03; `riding`'s `Rider::press`): the begin of the form's mount by `counter`, the
/// weapon's hide and `SetClientMounted (state, 12)`. What the game actions relay to the others.
fn press(client: &mut PickerClient, f: &mut Fixture, counter: i64, state: u64) -> Vec<RawMessage> {
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_1");
    let begin = [
        Param::Int64(MOUNT_ITEM as i64),
        Param::Int64(counter),
        Param::text(mount.into_bytes()),
    ];
    let hide = [Param::Int(0), Param::Uint(state), Param::Int(1)];
    let mounted = [Param::Uint(state), Param::Int(12)];
    let mut relays = Vec::new();
    for (event, params) in [
        (net_event::BEGIN_OR_QUEUE_INTERACTION, &begin[..]),
        (net_event::HIDE_EQUIPMENT_SLOT, &hide[..]),
        (net_event::SET_CLIENT_MOUNTED, &mounted[..]),
    ] {
        let others = client.answer(f, event, params).others;
        relays.extend(others.into_iter().flat_map(|(frame, _)| frame));
    }
    relays
}

/// Her client's tick taking her off the mount by the no-ride, and its word `SetClientMounted (0)`
/// (FACT `FUN_140771e20`, `FUN_140771220`): what the game actions relay to the others.
fn taken_off(client: &mut PickerClient, f: &mut Fixture) -> Vec<RawMessage> {
    let off = [Param::Uint(0), Param::Int(12)];
    let others = client.answer(f, net_event::SET_CLIENT_MOUNTED, &off).others;
    others.into_iter().flat_map(|(frame, _)| frame).collect()
}

/// Alice's whole entity as the first whole player data of hers in `told` shows her.
fn shown_alice(told: &[RawMessage]) -> Vec<u8> {
    let of_alice =
        |m: &&RawMessage| reading::parse_player_full_data(m).is_some_and(|p| p.entity == 41);
    shown_blob(told.iter().find(of_alice).expect("Alice shown"))
}

/// What a copy of `entity` shows: 0xA2 f0 and f2, whether it is mounted and on what kind, its
/// banner slot's hide flags (0x84 f2) and its rig's skeleton (0x50 f0).
fn copy_of(entity: &EntityView<'_>) -> (Option<Val>, Option<Val>, Option<Val>, Option<Val>) {
    let ride = entity.component(0xA2).unwrap();
    let flags = match entity.component(0x84).unwrap().field(2) {
        Some(Val::List(flags)) => flags.get(BANNER.0 as usize).cloned(),
        other => panic!("the hide flags: {other:?}"),
    };
    let rig = entity.component(0x50).unwrap().field(0);
    (ride.field(0), ride.field(2), flags, rig)
}

/// What everyone sees of the form (the owner's report: the others saw her form ridden on a small
/// mecha, and she saw her banner where the head had been). A copy's 0xA2 f0 is set at its spawn
/// alone and toggled at each relayed begin of the mount (FACT `FUN_1404ec3a0`, `FUN_140773730`),
/// so no begin of the form's mount is relayed, at its mount nor at its way out, nor a ride: Bob,
/// there at the mount, and Carol, who comes in the form, see her on foot in the form all along.
/// The Dreadnought has no `AP_flag` to hang her banner at (FACT `FUN_1407c0df0`), so the banner's
/// slot is hidden for her and the others while the form holds, in Carol's spawn too, and shown
/// again at its end.
#[test]
fn everyone_sees_the_form_on_foot_without_its_mount_or_banner() {
    let (mut f, mut to_alice, mut to_bob) = form_kit();
    let mut client = PickerClient::new(&f);
    let mut relays = press(&mut client, &mut f, 1, 1);
    assert!(f.host.members[&SessionId(1)].shape.is_some());
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let hidden = protocol::slot_hide_update(41, BANNER.0, BANNER.1);
    assert!(told.contains(&hidden) && seen.contains(&hidden));
    assert_eq!(
        look(&seen).1,
        Some(Val::Str(TITAN_SKELETON.to_owned())),
        "Bob sees the form"
    );

    // Carol comes before her client's tick takes her off the mount.
    let carol = f.account("Carol");
    let (mut to_carol, direct) = f.join(3, carol, 43);
    relays.extend(taken_off(&mut client, &mut f));
    let blob = shown_alice(&direct);
    let shown = EntityView::parse(&blob).unwrap();
    let on_foot = (Some(Val::Bool(false)), Some(Val::Int(protocol::ON_FOOT)));
    let formed = Some(Val::Str(TITAN_SKELETON.to_owned()));
    assert_eq!(
        copy_of(&shown),
        (
            on_foot.0.clone(),
            on_foot.1.clone(),
            Some(Val::Int(BANNER.1)),
            formed
        )
    );
    drain(&mut to_carol);

    // The way out: the mount key while the no-ride holds, and her client's word.
    relays.extend(press(&mut client, &mut f, 2, 1));
    relays.extend(taken_off(&mut client, &mut f));
    assert!(f.host.members[&SessionId(1)].shape.is_none());
    let begun = protocol::begin_interaction(41, MOUNT_ITEM as i64);
    assert!(!relays.contains(&begun), "a toggle of the copies");
    let kinds: Vec<Option<Val>> = deltas(&relays, 41, 0xa2)
        .iter()
        .map(|body| ComponentView::parse_delta(0xa2, body).unwrap().field(2))
        .collect();
    assert!(!kinds.is_empty());
    assert!(kinds.iter().all(|kind| *kind == on_foot.1), "{kinds:?}");
    let shown = protocol::slot_hide_update(41, BANNER.0, 0);
    for told in [&mut to_alice, &mut to_bob, &mut to_carol] {
        assert!(drain(told).contains(&shown));
    }
}

/// A throw other than the form's (the owner's bomb, which softlocked the form): its client's use
/// would wait for a key of the throw's animations that the Dreadnought never plays (FACT
/// `FUN_1407aa970`), holding the nuke and the mount key behind it, so its begin is cancelled to
/// Alice at once and its throw throws nothing; the nuke throws right after. Off the form the
/// bomb's begin is not refused.
#[test]
fn a_bomb_in_the_form_is_refused_and_the_nuke_still_throws() {
    let mut kit = mounted();
    let (base, ms) = (kit.client.base, Duration::from_millis);
    // Two bombs in her bag.
    let alice = kit.f.host.members[&SessionId(1)].account;
    let stack = [libretrv_world::ItemStack::new(BAG_BOMB, 2)];
    (kit.f.host)
        .grant_items(
            &mut kit.f.store,
            Actor::server(),
            "test",
            alice,
            &stack,
            "test",
        )
        .unwrap();
    let held = kit.f.host.registry.inventory(SessionId(1)).unwrap();
    let (.., slot) = (held.items())
        .find(|(.., slot)| slot.item.prefab == prefab_key(BAG_BOMB))
        .unwrap();
    let bomb = slot.item.id.0;
    drain(&mut kit.to_alice);
    let begin_bomb = |kit: &mut Mounted, counter: i64, late: u64| {
        let f = &mut kit.f;
        f.host.think(&mut f.store, base + ms(late));
        kit.client.late = ms(late);
        kit.client.begin(f, bomb, counter, BAG_BOMB);
        drain(&mut kit.to_alice)
    };
    let told = begin_bomb(&mut kit, 1, 61_000);
    assert!(told.contains(&protocol::cancel_interaction(41, 1)));
    let aim = [Param::Vec3f([1.0, 0.0, 0.0])];
    (kit.client).rpc(&mut kit.f, "SetAimDirectionAndFire", 57, bomb, 1, &aim);
    kit.f.host.think(&mut kit.f.store, base + ms(61_040));
    assert!(spawned(&drain(&mut kit.to_alice), SHELL).is_empty());
    kit.fire(2, 61_100);
    assert_eq!(spawned(&kit.told, BULLET).len(), 1, "the nuke");
    assert!(kit.told.contains(&protocol::cancel_interaction(41, 2)));
    kit.mount(0);
    kit.mount(1);
    kit.mount(0);
    assert!(kit.f.host.members[&SessionId(1)].shape.is_none());
    let told = begin_bomb(&mut kit, 3, 62_000);
    assert!(!told.contains(&protocol::cancel_interaction(41, 3)));
}

/// A world change or a queue in the form drops her from the world whole, so the form ends there
/// and is not carried: shown back as her class on foot, banner and all, she mounts the form's
/// mount again and the form starts again, its throw on her bar.
#[test]
fn a_world_change_ends_the_form_and_its_mount_starts_it_again() {
    let mut kit = mounted();
    let account = kit.f.host.members[&SessionId(1)].account;
    kit.f.host.leave(&mut kit.f.store, SessionId(1));
    drain(&mut kit.to_bob);
    let (mut to_alice, _) = kit.f.join(1, account, 41);
    assert!(kit.f.host.members[&SessionId(1)].shape.is_none());
    let instance = kit.f.host.registry().instance(kit.f.hub).unwrap();
    let held: Vec<String> = (instance.effects().on(EntityId(41)))
        .map(|effect| effect.prefab.clone())
        .collect();
    assert!(
        !held.contains(&prefab_key(POLYMORPH)) && !held.contains(&prefab_key(NO_RIDE)),
        "{held:?}"
    );
    let blob = shown_alice(&drain(&mut kit.to_bob));
    let (mounted, kind, banner, rig) = copy_of(&EntityView::parse(&blob).unwrap());
    assert_eq!(
        (mounted, kind, banner),
        (
            Some(Val::Bool(false)),
            Some(Val::Int(protocol::ON_FOOT)),
            Some(Val::Int(0))
        )
    );
    assert_ne!(rig, Some(Val::Str(TITAN_SKELETON.to_owned())));
    drain(&mut to_alice);
    let mut client = PickerClient::new(&kit.f);
    let mount = [Param::Uint(1), Param::Int(12)];
    client.answer(&mut kit.f, net_event::SET_CLIENT_MOUNTED, &mount);
    assert!(kit.f.host.members[&SessionId(1)].shape.is_some());
    assert!(bar_item(&drain(&mut to_alice), THROW).is_some());
}
