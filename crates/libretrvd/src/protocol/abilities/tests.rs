//! Each ability form built with made-up values and read back through libretrv-entity's decoder
//! against the component schema, as `protocol::tests` does for the older forms.

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_entity::{Change, ComponentView, Note, Obj, UpdateView, Val, wires};

use super::*;
use crate::world::net_event::parse_params;

/// A made-up player, mob, item and effects.
const OWN: u64 = 0x0001_2001;
const MOB: u64 = 0x0001_3002;
const ITEM: u64 = 0x0001_4003;
const SOURCE: u64 = 0x0001_5004;

fn round_trip(message: &RawMessage) -> RawMessage {
    RawMessage::parse_hinted(message.encode().unwrap(), &wire::HINTS).unwrap()
}

/// A net event's name, actor, field 4 and parameters, read back from its bytes.
fn event(message: &RawMessage) -> (String, u64, Option<u32>, Vec<Param>) {
    let event = wire::WorldNetEvent::from_raw(&round_trip(message)).unwrap();
    (
        event.event_name.clone(),
        event.entity_id,
        event.event_constant,
        parse_params(&event.params.bytes).unwrap(),
    )
}

/// An update's entity and component run, read back from its bytes.
fn update(message: &RawMessage) -> (u64, Vec<u8>) {
    let message = round_trip(message);
    let update = wire::WorldEntityUpdate::from_raw(&message).unwrap();
    (update.entity_or_container_id as u64, update.state.to_vec())
}

/// The only component of an update's run, which must read without notes.
fn only<'a>(run: &'a [u8], component: u64) -> ComponentView<'a> {
    let view = UpdateView::parse(run).unwrap();
    assert_eq!(view.wires().collect::<Vec<_>>(), [component]);
    let body = view.component(component).unwrap();
    assert_eq!(body.notes(), [], "{component:#x}");
    body.clone()
}

/// The fields an object sets in its first section, in order.
fn numbers(obj: &Obj) -> Vec<u64> {
    (0..32).filter(|num| obj.get(0, *num).is_some()).collect()
}

#[test]
fn the_owners_energy_goes_as_an_int_on_the_health_component() {
    let (name, actor, component, params) = event(&set_combat_energy_local(OWN, -12));
    assert_eq!(
        (name.as_str(), actor, component),
        ("SetCombatEnergyLocal", OWN, Some(1))
    );
    assert_eq!(params, [Param::Int(-12)]);
}

#[test]
fn a_cooldown_starts_whole_ticks_by_its_time_left_and_ends_by_its_path() {
    let started = CooldownEntry {
        path: "abilities/zq/made_up_ward",
        duration: 12.0,
        vfx: "$VFX_ZQ_READY",
        sound: "$SFX_ZQ_READY",
        remaining: 11.5,
        charges: 0,
        max_charges: 1,
        no_reduction: false,
    };
    let plain = CooldownEntry {
        path: "abilities/zq/made_up_bolt",
        vfx: "",
        sound: "",
        no_reduction: true,
        ..started
    };
    let message = cooldowns_update(
        OWN,
        &[
            CooldownChange::Started(started),
            CooldownChange::Started(plain),
            CooldownChange::Remaining {
                path: "abilities/zq/made_up_dash",
                remaining: 0.75,
                charges: Some(2),
            },
            CooldownChange::Removed("abilities/zq/made_up_hook"),
        ],
        3,
    );
    let (entity, run) = update(&message);
    assert_eq!(entity, OWN);
    let cooldowns = only(&run, COOLDOWNS_COMPONENT);
    let patch = cooldowns.named_patch(0, 2).unwrap();
    assert_eq!(patch.count, 3);
    assert_eq!(patch.removed, ["abilities/zq/made_up_hook"]);
    let entry = |name: &str| {
        patch
            .entries
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, change)| change.clone())
            .unwrap()
    };
    // A start is the whole entry, the strings only where set and f8 only when true.
    let Change::Replace(Val::Obj(ward)) = entry("abilities/zq/made_up_ward") else {
        panic!("not a fresh entry");
    };
    assert_eq!(numbers(&ward), [0, 2, 3, 4, 5, 6, 7]);
    assert_eq!(
        ward.get(0, 0),
        Some(&Val::Str("abilities/zq/made_up_ward".into()))
    );
    assert_eq!(ward.get(0, 2), Some(&Val::F64(12.0)));
    assert_eq!(ward.get(0, 3), Some(&Val::Str("$VFX_ZQ_READY".into())));
    assert_eq!(ward.get(0, 4), Some(&Val::Str("$SFX_ZQ_READY".into())));
    assert_eq!(ward.get(0, 5), Some(&Val::F64(11.5)));
    assert_eq!(
        (ward.get(0, 6), ward.get(0, 7)),
        (Some(&Val::Int(0)), Some(&Val::Int(1)))
    );
    let Change::Replace(Val::Obj(bolt)) = entry("abilities/zq/made_up_bolt") else {
        panic!("not a fresh entry");
    };
    assert_eq!(numbers(&bolt), [0, 2, 5, 6, 7, 8]);
    assert_eq!(bolt.get(0, 8), Some(&Val::Bool(true)));
    // The time left alone, patched in place.
    let Change::Update(Val::Obj(dash)) = entry("abilities/zq/made_up_dash") else {
        panic!("not a patch");
    };
    assert_eq!(numbers(&dash), [5, 6]);
    assert_eq!(dash.get(0, 5), Some(&Val::F64(0.75)));
    assert_eq!(dash.get(0, 6), Some(&Val::Int(2)));
}

/// The applier's snare, the hit's stun and the damage over time of the made-up effects below.
fn snare() -> EffectAdd<'static> {
    EffectAdd {
        id: 0x0002_0001,
        prefab: "abilities/zq/made_up_snare",
        component: 0x110,
        holder: MOB,
        source: Some(SOURCE),
        start: 1234.5,
        next_tick: None,
        swapped_from: None,
        slot_types: &[],
        transient: true,
        caster: Some(Allegiance {
            caster: OWN,
            team: PLAYER_TEAM,
            origin: OWN,
        }),
        rode: false,
        look_of: None,
        factor: None,
        shown: None,
    }
}

/// The overrides of an added effect's prefab reference, read back with its id and path.
fn reference(change: &Change) -> (String, i64, Vec<(u64, Vec<u8>)>) {
    let Change::Replace(Val::Obj(entry)) = change else {
        panic!("not a fresh entry: {change:?}");
    };
    assert_eq!(numbers(entry), [0], "the entry holds the reference alone");
    let Some(Val::Prefab {
        path,
        id,
        overrides,
    }) = entry.get(0, 0)
    else {
        panic!("not a prefab reference");
    };
    (path.clone(), *id, overrides.clone())
}

#[test]
fn an_effect_is_added_as_a_prefab_reference_with_its_overrides() {
    let stun = EffectAdd {
        id: 0x0002_0002,
        prefab: "abilities/zq/made_up_stun",
        component: 0x1e4,
        source: None,
        transient: false,
        ..snare()
    };
    let burn = EffectAdd {
        id: 0x0002_0003,
        prefab: "abilities/zq/made_up_burn",
        component: 0x138,
        next_tick: Some(1235.0),
        ..snare()
    };
    let message = effects_update(
        MOB,
        &[
            EffectMapChange {
                map: EffectMap::F0,
                changes: vec![EffectChange::Added(stun)],
                size: 2,
            },
            EffectMapChange {
                map: EffectMap::F1,
                changes: vec![EffectChange::Added(snare()), EffectChange::Added(burn)],
                size: 2,
            },
        ],
    )
    .unwrap();
    let (entity, run) = update(&message);
    assert_eq!(entity, MOB);
    let effects = only(&run, EFFECTS_COMPONENT);
    assert_eq!(effects.fields(0), [0, 1]);

    // f0: the stun, its section 0 without a source, no tags, its caster's 0x0C.
    let hits = effects.patch(0, 0).unwrap();
    assert_eq!((hits.count, hits.removed.len()), (2, 0));
    assert_eq!(hits.entries.len(), 1);
    assert_eq!(hits.entries[0].0, 0x0002_0002);
    let (path, id, overrides) = reference(&hits.entries[0].1);
    assert_eq!(
        (path.as_str(), id),
        ("abilities/zq/made_up_stun", 0x0002_0002)
    );
    let wires_of = |overrides: &[(u64, Vec<u8>)]| -> Vec<u64> {
        overrides.iter().map(|(wire, _)| *wire).collect()
    };
    assert_eq!(wires_of(&overrides), [0x1e4, wires::TEAM]);
    let effect = ComponentView::parse_delta(0x1e4, &overrides[0].1).unwrap();
    assert_eq!(effect.notes(), []);
    assert_eq!((effect.fields(0), effect.fields(1)), (vec![0, 5], vec![]));
    assert_eq!(effect.get(0, 0), Some(Val::I64(MOB as i64)));
    assert_eq!(effect.get(0, 5), Some(Val::F64(1234.5)));
    let team = ComponentView::parse_delta(wires::TEAM, &overrides[1].1).unwrap();
    assert_eq!(team.fields(0), [0, 1, 2]);
    assert_eq!(
        (team.get(0, 0), team.get(0, 1), team.get(0, 2)),
        (
            Some(Val::I64(OWN as i64)),
            Some(Val::I64(PLAYER_TEAM)),
            Some(Val::I64(OWN as i64))
        )
    );

    // f1: the snare with its source and `transient`, the burn with its next tick in section 1.
    let applied = effects.patch(0, 1).unwrap();
    assert_eq!(applied.count, 2);
    assert_eq!(
        applied
            .entries
            .iter()
            .map(|(key, _)| *key)
            .collect::<Vec<_>>(),
        [0x0002_0001, 0x0002_0003]
    );
    let (_, _, overrides) = reference(&applied.entries[0].1);
    assert_eq!(wires_of(&overrides), [0x110, wires::TAGS, wires::TEAM]);
    let effect = ComponentView::parse_delta(0x110, &overrides[0].1).unwrap();
    assert_eq!(effect.fields(0), [0, 1, 5]);
    assert_eq!(effect.get(0, 1), Some(Val::I64(SOURCE as i64)));
    let tags = ComponentView::parse_delta(wires::TAGS, &overrides[1].1).unwrap();
    assert_eq!(tags.notes(), []);
    assert_eq!(
        tags.get(0, 1),
        Some(Val::List(vec![Val::Str("transient".into())]))
    );
    let (_, _, overrides) = reference(&applied.entries[1].1);
    let burn = ComponentView::parse_delta(0x138, &overrides[0].1).unwrap();
    assert_eq!(burn.notes(), []);
    assert_eq!((burn.fields(0), burn.fields(1)), (vec![0, 1, 5], vec![7]));
    assert_eq!(burn.get(1, 7), Some(Val::F64(1235.0)));
}

#[test]
fn a_refresh_patches_the_effect_in_place_and_names_it_in_its_rpc() {
    let message = effects_update(
        MOB,
        &[
            EffectMapChange {
                map: EffectMap::F0,
                changes: vec![
                    EffectChange::Refreshed(EffectRefresh {
                        id: 0x0002_0004,
                        component: 0x110,
                        source: None,
                        start: 1300.25,
                        grown: &[],
                    }),
                    EffectChange::Removed(0x0002_0005),
                ],
                size: 1,
            },
            EffectMapChange {
                map: EffectMap::F1,
                changes: vec![EffectChange::Refreshed(EffectRefresh {
                    id: 0x0002_0001,
                    component: 0x110,
                    source: Some(SOURCE),
                    start: 1300.25,
                    grown: &[],
                })],
                size: 1,
            },
        ],
    )
    .unwrap();
    let (_, run) = update(&message);
    let effects = only(&run, EFFECTS_COMPONENT);
    for (map, source) in [(0, None), (1, Some(Val::I64(SOURCE as i64)))] {
        let patch = effects.patch(0, map).unwrap();
        assert_eq!(patch.count, 1);
        let Change::Update(Val::Obj(entry)) = &patch.entries[0].1 else {
            panic!("not a patch in place");
        };
        let Some(Val::Patch { changes }) = entry.get(0, 0) else {
            panic!("not a patch of the effect it holds");
        };
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0, 0x110);
        let effect = ComponentView::parse_delta(0x110, &changes[0].1).unwrap();
        assert_eq!(effect.notes(), []);
        assert_eq!(effect.get(0, 1), source);
        assert_eq!(effect.get(0, 5), Some(Val::F64(1300.25)));
    }
    assert_eq!(effects.patch(0, 0).unwrap().removed, [0x0002_0005]);

    // The RPC of the refresh: the effect, the RPC's name, 0x110's index and the empty list.
    let (name, actor, component, params) = event(&effect_refresh_rpc(MOB, 0x0002_0001, 0x110));
    assert_eq!(
        (name.as_str(), actor, component),
        ("ReceiveEffectRPC", MOB, Some(129))
    );
    assert_eq!(
        params,
        [
            Param::Int64(0x0002_0001),
            Param::text("ResetActivationTime"),
            Param::Int(136),
            Param::text(vec![0x00]),
        ]
    );
    // A shield's cut goes in the same form on its holder: 0x20A's index 261.
    let (name, actor, component, params) = event(&on_damage_modified(MOB, 0x0002_0001));
    assert_eq!(
        (name.as_str(), actor, component, &params[1..3]),
        (
            "ReceiveEffectRPC",
            MOB,
            Some(129),
            &[Param::text("OnDamageModified"), Param::Int(261)][..]
        )
    );
}

#[test]
fn an_effect_whose_component_lacks_a_field_of_its_form_is_refused() {
    // 0x110 has no section-1 f7, the next tick of a damage over time.
    let wrong = EffectAdd {
        next_tick: Some(1.0),
        ..snare()
    };
    let maps = [EffectMapChange {
        map: EffectMap::F1,
        changes: vec![EffectChange::Added(wrong)],
        size: 1,
    }];
    assert!(effects_delta(&maps).is_err());
    // Nor is a component the schema does not have.
    let unknown = EffectAdd {
        component: 0x3,
        ..snare()
    };
    let maps = [EffectMapChange {
        map: EffectMap::F1,
        changes: vec![EffectChange::Added(unknown)],
        size: 1,
    }];
    assert!(effects_delta(&maps).is_err());
}

#[test]
fn modifiers_leave_their_defaults_out_and_carry_their_source() {
    let stun = ModifierEntry {
        key: 4,
        stat: 8,
        op: 4,
        amount: 0.0,
        label: "zq_stun",
        source: 0x0002_0002,
        flags: DEFAULT_MODIFIER_FLAGS,
    };
    let cast = ModifierEntry {
        key: 5,
        stat: 8,
        op: 4,
        amount: 0.25,
        label: "",
        source: ITEM as i64,
        flags: DEFAULT_MODIFIER_FLAGS,
    };
    let message = modifiers_update(MOB, &[stun, cast], &[2, 3], 4);
    let (entity, run) = update(&message);
    assert_eq!(entity, MOB);
    let stats = only(&run, wires::STATS);
    let patch = stats.patch(0, 1).unwrap();
    assert_eq!(patch.count, 4);
    assert_eq!(patch.removed, [2, 3]);
    let fresh = |at: usize| {
        let (key, Change::Replace(Val::Obj(entry))) = &patch.entries[at] else {
            panic!("not a fresh entry");
        };
        (*key, entry.clone())
    };
    let (key, entry) = fresh(0);
    assert_eq!((key, numbers(&entry)), (4, vec![0, 1, 3, 4]));
    assert_eq!(entry.get(0, 3), Some(&Val::Str("zq_stun".into())));
    assert_eq!(entry.get(0, 4), Some(&Val::I64(0x0002_0002)));
    let (key, entry) = fresh(1);
    assert_eq!((key, numbers(&entry)), (5, vec![0, 1, 2, 4]));
    assert_eq!(entry.get(0, 2), Some(&Val::F32(0.25)));
    assert_eq!(entry.get(0, 4), Some(&Val::I64(ITEM as i64)));
    // The last one gone: a removal and a size of 0.
    let (_, run) = update(&modifiers_update(MOB, &[], &[4], 0));
    let patch = only(&run, wires::STATS).patch(0, 1).unwrap();
    assert_eq!((patch.count, patch.removed), (0, vec![4]));
}

#[test]
fn a_mobs_sheet_carries_its_walking_slow_and_an_effects_snare_in_one_delta() {
    // The walking slow as the mob's sheet holds it: no source, its own flags.
    let walk = ModifierEntry {
        key: 0,
        stat: 8,
        op: 4,
        amount: 0.3,
        label: "zq_walk",
        source: super::super::NO_SOURCE,
        flags: 51,
    };
    let snare = ModifierEntry {
        key: 6,
        stat: 8,
        op: 4,
        amount: 0.5,
        label: "zq_snare",
        source: MOB as i64,
        flags: DEFAULT_MODIFIER_FLAGS,
    };
    // A shooting mob's cast slow stays in the map: three entries after the change.
    let (_, run) = update(&modifiers_update(MOB, &[walk, snare], &[], 3));
    let patch = only(&run, wires::STATS).patch(0, 1).unwrap();
    assert_eq!(patch.count, 3);
    let fresh: Vec<(u64, Obj)> = patch
        .entries
        .iter()
        .map(|(key, change)| {
            let Change::Replace(Val::Obj(entry)) = change else {
                panic!("not a fresh entry");
            };
            (*key, entry.clone())
        })
        .collect();
    let (key, entry) = &fresh[0];
    assert_eq!((*key, numbers(entry)), (0, vec![0, 1, 2, 3, 4, 5]));
    assert_eq!(entry.get(0, 4), Some(&Val::I64(-1)));
    assert_eq!(entry.get(0, 5), Some(&Val::Int(51)));
    let (key, entry) = &fresh[1];
    assert_eq!((*key, numbers(entry)), (6, vec![0, 1, 2, 3, 4]));
    assert_eq!(entry.get(0, 4), Some(&Val::I64(MOB as i64)));
}

#[test]
fn an_effects_hit_sends_the_effect_form_and_the_hit_window() {
    let (name, actor, component, params) = event(&effect_damage_received(MOB, OWN, false, 1));
    assert_eq!(
        (name.as_str(), actor, component),
        ("DamageReceived", MOB, Some(1))
    );
    assert_eq!(
        params,
        [
            Param::Int(0),
            Param::Int64(OWN as i64),
            Param::Int64(0),
            Param::Int(1)
        ]
    );
    // One cast by no one names its holder (OBSERVED S1, a bloom's death).
    let (_, _, _, params) = event(&effect_damage_received(MOB, 0, true, 1));
    assert_eq!(params[1..3], [Param::Int64(0), Param::Int64(MOB as i64)]);
    let (name, actor, component, params) = event(&set_hit_invincibility(MOB));
    assert_eq!(
        (name.as_str(), actor, component),
        ("SetHitInvincibility", MOB, Some(1))
    );
    assert_eq!(params, [Param::Uint(2)]);
}

#[test]
fn a_hit_that_took_nothing_is_on_damage_dealt_of_zero_alone() {
    let (name, actor, component, params) = event(&nothing_dealt(OWN, MOB));
    assert_eq!(
        (name.as_str(), actor, component),
        ("OnDamageDealt", OWN, Some(1))
    );
    assert_eq!(params, [Param::Int64(MOB as i64), Param::Int64(0)]);
}

/// A spawn's fields, its prefab path and its override run, read back from its bytes.
fn spawn_parts(message: &RawMessage) -> (Vec<u32>, String, Vec<u8>) {
    let message = round_trip(message);
    assert_eq!(message.type_id, wire::WorldSpawnEntity::TYPE_ID);
    let spawn = wire::WorldSpawnEntity::from_raw(&message).unwrap();
    let numbers = message.fields.iter().map(|field| field.num).collect();
    let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    (numbers, spawn.asset_path.unwrap(), run)
}

/// The stats of a made-up caster: stat i at i / 2.
fn caster_stats() -> [f32; 47] {
    std::array::from_fn(|stat| stat as f32 * 0.5)
}

#[test]
fn an_icicle_spawns_in_form_a_with_its_flight_its_model_and_its_casters_stats() {
    let stats = caster_stats();
    let icicle = AbilityEntitySpawn {
        entity: 0x0003_0001,
        prefab: "abilities/zq/made_up_icicle",
        position: [70.25, 90.5, -12.0],
        rotation: Some(yaw_quaternion(1.5)),
        world_time: Some(2000.5),
        velocity: Some([0.75, 3.25, -2.0]),
        model: Some(Model {
            blueprint: "zq_made_up_weapon.blueprint",
            scale: 0.25,
        }),
        caster: OWN,
        team: None,
        parent: None,
        stats: Some(InheritedStats::All(&stats)),
        health: None,
        capped_at: None,
        effects: &[],
        scale: Some(0.75),
        mask: Some(1),
        life: None,
        trap: false,
        fishing: None,
        gravity: None,
    };
    let birth = ability_entity_spawn(&icicle).unwrap();
    assert_eq!(birth.len(), 2, "the spawn and its spawner's settings");
    let (numbers, path, run) = spawn_parts(&birth[0]);
    // No owner and no draw: no client predicts it.
    assert_eq!(numbers, [0, 1, 2, 3, 4, 5]);
    assert_eq!(path, "abilities/zq/made_up_icicle");
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [
            wires::TRANSFORM,
            wires::PROJECTILE,
            MODEL_COMPONENT,
            wires::TEAM,
            PARTS_COMPONENT,
            wires::STATS
        ]
    );
    // Each reads as the schema has it; the reader reports the clock in 0xAE f1, which the client
    // never writes and the official server sent.
    for component in view.components() {
        let expected = if component.wire() == wires::PROJECTILE {
            vec![Note::NeverSent { section: 0, num: 1 }]
        } else {
            Vec::new()
        };
        assert_eq!(component.notes(), expected, "{:#x}", component.wire());
    }
    let component = |wire| view.component(wire).unwrap();
    assert_eq!(component(wires::TRANSFORM).fields(0), [0, 1, 6]);
    assert_eq!(
        component(wires::TRANSFORM).get(0, 0),
        Some(Val::Floats(vec![70.25, 90.5, -12.0]))
    );
    assert_eq!(
        component(wires::TRANSFORM).get(0, 1),
        Some(Val::Floats(vec![0.75, 3.25, -2.0]))
    );
    assert_eq!(component(wires::PROJECTILE).fields(0), [1]);
    assert_eq!(
        component(wires::PROJECTILE).get(0, 1),
        Some(Val::F32(2000.5))
    );
    assert_eq!(
        component(MODEL_COMPONENT).get(0, 0),
        Some(Val::Str("zq_made_up_weapon.blueprint".into()))
    );
    assert_eq!(component(wires::TEAM).fields(0), [0]);
    assert_eq!(component(PARTS_COMPONENT).fields(0), [4, 5]);
    assert_eq!(component(PARTS_COMPONENT).get(0, 5), Some(Val::F32(0.25)));
    let Some(Val::List(carried)) = component(wires::STATS).get(0, 0) else {
        panic!("not the whole stats");
    };
    assert_eq!(carried.len(), 47);
    assert_eq!(carried[2], Val::F32(1.0));

    // Then, in the same frame, its scale and its collision mask.
    let (entity, run) = update(&birth[1]);
    assert_eq!(entity, 0x0003_0001);
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [wires::TRANSFORM, wires::PROJECTILE]
    );
    for component in view.components() {
        assert_eq!(component.notes(), [], "{:#x}", component.wire());
    }
    let component = |wire| view.component(wire).unwrap();
    assert_eq!(component(wires::TRANSFORM).fields(0), [4]);
    assert_eq!(component(wires::TRANSFORM).get(0, 4), Some(Val::F32(0.75)));
    assert_eq!(component(wires::PROJECTILE).fields(0), [6]);
    assert_eq!(component(wires::PROJECTILE).get(0, 6), Some(Val::Int(1)));
    // The mask alone, or neither: an update of the mask alone, or none.
    let masked = ability_entity_spawn(&AbilityEntitySpawn {
        scale: None,
        ..icicle
    })
    .unwrap();
    let (_, run) = update(&masked[1]);
    assert_eq!(
        UpdateView::parse(&run).unwrap().wires().collect::<Vec<_>>(),
        [wires::PROJECTILE]
    );
    let plain = AbilityEntitySpawn {
        scale: None,
        mask: None,
        ..icicle
    };
    assert_eq!(ability_entity_spawn(&plain).unwrap().len(), 1);
}

#[test]
fn an_explosion_names_its_caster_and_its_parent_and_an_impact_entity_holds_its_effects() {
    let explosion = AbilityEntitySpawn {
        entity: 0x0003_0002,
        prefab: "abilities/zq/made_up_explosion",
        position: [70.0, 85.0, -12.0],
        rotation: None,
        world_time: None,
        velocity: None,
        model: None,
        caster: OWN,
        team: None,
        parent: Some(MOB),
        stats: Some(InheritedStats::Some(&[(1, 30.0), (7, 0.5)])),
        health: None,
        capped_at: None,
        effects: &[],
        scale: None,
        mask: None,
        life: None,
        trap: false,
        fishing: None,
        gravity: None,
    };
    let birth = ability_entity_spawn(&explosion).unwrap();
    assert_eq!(birth.len(), 1);
    let (_, _, run) = spawn_parts(&birth[0]);
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [wires::TRANSFORM, wires::TEAM, wires::STATS]
    );
    let team = view.component(wires::TEAM).unwrap();
    assert_eq!(team.fields(0), [0, 2]);
    assert_eq!(team.get(0, 2), Some(Val::I64(MOB as i64)));
    // What a ring threw says its velocity, and one its prefab caps its birth in 0x162 f5, before
    // its stats (OBSERVED, 14 cyclones).
    let thrown = AbilityEntitySpawn {
        velocity: Some([1.0, 4.0, -2.0]),
        capped_at: Some(12.5),
        ..explosion
    };
    let (_, _, run) = spawn_parts(&ability_entity_spawn(&thrown).unwrap()[0]);
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [wires::TRANSFORM, wires::TEAM, 0x162, wires::STATS]
    );
    let transform = view.component(wires::TRANSFORM).unwrap();
    assert_eq!(transform.fields(0), [0, 1]);
    let cap = view.component(0x162).unwrap();
    assert_eq!(cap.notes(), []);
    assert_eq!(cap.get(0, 5), Some(Val::F64(12.5)));
    // One of a team its prefab does not hold names it in f1 (Mini Bloom's seed, S1).
    let seed = AbilityEntitySpawn {
        team: Some(PLAYER_TEAM),
        parent: Some(OWN),
        ..explosion
    };
    let (_, _, run) = spawn_parts(&ability_entity_spawn(&seed).unwrap()[0]);
    let view = UpdateView::parse(&run).unwrap();
    let team = view.component(wires::TEAM).unwrap();
    assert_eq!(team.notes(), []);
    let own = Some(Val::I64(OWN as i64));
    let fields = (team.get(0, 0), team.get(0, 1), team.get(0, 2));
    assert_eq!(fields, (own.clone(), Some(Val::I64(PLAYER_TEAM)), own));
    // The stats named, in place in the 47.
    let stats = view.component(wires::STATS).unwrap();
    assert_eq!(stats.notes(), []);
    let patch = stats.patch(0, 0).unwrap();
    assert_eq!(patch.count, 47);
    assert_eq!(
        patch.entries,
        [
            (1, Change::Update(Val::F32(30.0))),
            (7, Change::Update(Val::F32(0.5)))
        ]
    );
    // A fuse carries its health after its team (OBSERVED 2 of 2).
    let fuse = AbilityEntitySpawn {
        stats: None,
        parent: None,
        health: Some(1000.0),
        ..explosion
    };
    let (_, _, run) = spawn_parts(&ability_entity_spawn(&fuse).unwrap()[0]);
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [wires::TRANSFORM, wires::TEAM, wires::HEALTH]
    );
    let health = view.component(wires::HEALTH).unwrap();
    assert_eq!(health.get(0, 22), Some(Val::F64(1000.0)));
    // An impact entity with an effect from its birth, in 0x102 f1, which came from the holder.
    let held = [(
        EffectMap::F1,
        EffectAdd {
            holder: 0x0003_0003,
            component: 0x1f4,
            transient: true,
            caster: Some(Allegiance {
                caster: OWN,
                team: PLAYER_TEAM,
                origin: 0x0003_0003,
            }),
            ..snare()
        },
    )];
    let impact = AbilityEntitySpawn {
        entity: 0x0003_0003,
        prefab: "abilities/zq/made_up_impact",
        parent: None,
        stats: None,
        health: None,
        effects: &held,
        ..explosion
    };
    let (_, _, run) = spawn_parts(&ability_entity_spawn(&impact).unwrap()[0]);
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [wires::TRANSFORM, wires::TEAM, EFFECTS_COMPONENT]
    );
    let effects = view.component(EFFECTS_COMPONENT).unwrap();
    assert_eq!(effects.notes(), []);
    let patch = effects.patch(0, 1).unwrap();
    assert_eq!(patch.count, 1);
    let (path, id, overrides) = reference(&patch.entries[0].1);
    assert_eq!(
        (path.as_str(), id),
        ("abilities/zq/made_up_snare", 0x0002_0001)
    );
    assert_eq!(
        overrides.iter().map(|(wire, _)| *wire).collect::<Vec<_>>(),
        [0x1f4, wires::TAGS, wires::TEAM]
    );
    let effect = ComponentView::parse_delta(0x1f4, &overrides[0].1).unwrap();
    assert_eq!(effect.notes(), []);
    assert_eq!(effect.get(0, 0), Some(Val::I64(0x0003_0003)));
    // Its caster in f0 and f1, and in f2 the holder it came from, not the caster.
    let team = ComponentView::parse_delta(wires::TEAM, &overrides[2].1).unwrap();
    assert_eq!(team.notes(), []);
    assert_eq!(
        (team.get(0, 0), team.get(0, 1), team.get(0, 2)),
        (
            Some(Val::I64(OWN as i64)),
            Some(Val::I64(PLAYER_TEAM)),
            Some(Val::I64(0x0003_0003))
        )
    );
    // One put on as a hit's goes in f0 (the 103-463 capture's Hydrakken pools).
    let in_f0 = [(EffectMap::F0, held[0].1)];
    let pool = AbilityEntitySpawn {
        effects: &in_f0,
        ..impact
    };
    let (_, _, run) = spawn_parts(&ability_entity_spawn(&pool).unwrap()[0]);
    let view = UpdateView::parse(&run).unwrap();
    let effects = view.component(EFFECTS_COMPONENT).unwrap();
    let count = |field| effects.patch(0, field).map(|patch| patch.count);
    assert_eq!((count(0), count(1)), (Some(1), None));
    // A stat past the 47 is refused, and the entity goes as an object.
    let wrong = AbilityEntitySpawn {
        stats: Some(InheritedStats::Some(&[(47, 1.0)])),
        ..explosion
    };
    assert!(ability_entity_spawn(&wrong).is_err());
    let gone = round_trip(&super::super::object_despawn(
        0x0003_0002,
        [70.0, 85.0, -12.0],
    ));
    assert_eq!(gone.type_id, wire::WorldEntityPosition::TYPE_ID);
    assert_eq!(
        gone.fields
            .iter()
            .map(|field| field.num)
            .collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
}

#[test]
fn a_trap_s_fireball_spawns_with_its_life_and_mask_no_team_and_a_rotation_only_when_turned() {
    let fireball = AbilityEntitySpawn {
        entity: 0x0003_0004,
        prefab: "abilities/zq/made_up_trap_bullet",
        position: [70.5, 90.5, -11.4],
        rotation: Some(yaw_quaternion(0.0)),
        world_time: Some(853.5),
        velocity: Some([0.0, 0.0, 10.0]),
        model: None,
        caster: 0,
        team: None,
        parent: None,
        stats: None,
        health: None,
        capped_at: None,
        effects: &[],
        scale: None,
        mask: Some(0xB),
        life: Some(3.0),
        trap: true,
        fishing: None,
        gravity: None,
    };
    let birth = ability_entity_spawn(&fireball).unwrap();
    assert_eq!(birth.len(), 1, "the spawn alone");
    let (numbers, _, run) = spawn_parts(&birth[0]);
    assert_eq!(numbers, [0, 1, 2, 3, 4, 5]);
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [wires::TRANSFORM, wires::PROJECTILE]
    );
    assert_eq!(view.component(wires::TRANSFORM).unwrap().fields(0), [0, 1]);
    let projectile = view.component(wires::PROJECTILE).unwrap();
    assert_eq!(projectile.notes(), [Note::NeverSent { section: 0, num: 1 }]);
    assert_eq!(projectile.fields(0), [1, 2, 6]);
    assert_eq!(projectile.get(0, 2), Some(Val::F32(3.0)));
    assert_eq!(projectile.get(0, 6), Some(Val::Int(0xB)));
    // Turned, it carries its rotation; of a team its prefab does not hold, 0x0C f1 alone.
    let turned = AbilityEntitySpawn {
        rotation: Some(yaw_quaternion(std::f32::consts::FRAC_PI_2)),
        team: Some(2),
        ..fireball
    };
    let (_, _, run) = spawn_parts(&ability_entity_spawn(&turned).unwrap()[0]);
    let view = UpdateView::parse(&run).unwrap();
    let fields = |wire| view.component(wire).unwrap().fields(0);
    assert_eq!(fields(wires::TRANSFORM), [0, 1, 6]);
    assert_eq!(fields(wires::TEAM), [1]);
}

/// A spawn its spawner turns carries the whole rotation in 0x2E f6, an unturned one its yaw.
#[test]
fn a_spawn_its_spawner_turns_carries_the_whole_rotation_and_an_unturned_one_its_yaw() {
    use libretrv_world::ability_entities::spawn_rotation;
    let f6 = |rotation: Option<[f32; 4]>| {
        let spear = AbilityEntitySpawn {
            entity: 0x0003_0005,
            prefab: "abilities/zq/made_up_spear",
            position: [70.0, 85.0, -12.0],
            rotation,
            world_time: None,
            velocity: None,
            model: None,
            caster: OWN,
            team: None,
            parent: None,
            stats: None,
            health: None,
            capped_at: None,
            effects: &[],
            scale: None,
            mask: None,
            life: None,
            trap: false,
            fishing: None,
            gravity: None,
        };
        let (_, _, run) = spawn_parts(&ability_entity_spawn(&spear).unwrap()[0]);
        let view = UpdateView::parse(&run).unwrap();
        view.component(wires::TRANSFORM).unwrap().get(0, 6)
    };
    let yaw = 30_f32.to_radians();
    for turned in [Some(yaw), None].map(|yaw| spawn_rotation(yaw, [90.0, 0.0, 0.0])) {
        let q = turned.unwrap();
        let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(
            q.iter().all(|v| v.is_finite()) && (length - 1.0).abs() < 1e-6,
            "{q:?}"
        );
        assert_eq!(f6(turned), Some(Val::Floats(q.to_vec())));
    }
    let bits = |q: [f32; 4]| q.map(f32::to_bits);
    let unturned = spawn_rotation(Some(yaw), [0.0; 3]).unwrap();
    assert_eq!(bits(unturned), bits(yaw_quaternion(yaw)));
    assert_eq!(
        f6(Some(unturned)),
        Some(Val::Floats(yaw_quaternion(yaw).to_vec()))
    );
    assert_eq!(f6(spawn_rotation(None, [0.0; 3])), None);
}
