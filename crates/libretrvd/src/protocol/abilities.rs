//! The wire forms of class abilities: energy, cooldowns, effects and their modifiers, the hit
//! events of an effect, and the entities an ability spawns.

use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    AREA_CAP_COMPONENT, BOBBER_COMPONENT, DAMAGE_MODIFIER_COMPONENT, EQUIPMENT_ABILITY_COMPONENT,
};
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val, wires};
use libretrv_world::GrownHit;
use libretrv_world::fishing::FishingSpawn;
use libretrv_world::stats::STAT_COUNT;

use super::entities::{entity_update, object_spawn, yaw_quaternion};
use super::events::{HEALTH_COMPONENT_ID, action_event, on_damage_dealt};
use crate::world::net_event::{self, EFFECTS_COMPONENT_ID, Param};

/// The effects component, the holder of an entity's effects in three big maps f0, f1 and f2
/// (registry index 129; `FUN_1406c0fa0`, `FUN_1406bf3c0`).
pub(crate) const EFFECTS_COMPONENT: u64 = 0x102;

/// The cooldowns component, whose f2 maps an item's path to its cooldown (registry index
/// 137).
pub(crate) const COOLDOWNS_COMPONENT: u64 = 0x112;

/// The blueprint model component: f0 the model's blueprint (`FUN_14020de10`).
pub(crate) const MODEL_COMPONENT: u64 = 0x4a;

/// The attached parts component: f4 a string and f5 a float of default 1/12. What the
/// client does with them is unknown. Every icicle carries the model's blueprint in f4
/// and a float in f5.
pub(crate) const PARTS_COMPONENT: u64 = 0x178;

/// The effect RPC a refresh sends: `ResetActivationTime` (every `ReceiveEffectRPC` of
/// the capture).
pub(crate) const RESET_ACTIVATION_TIME: &str = "ResetActivationTime";

/// The payload of `ResetActivationTime`: one byte, 00, the closing byte of an empty parameter
/// list.
pub(crate) const EMPTY_RPC_PAYLOAD: [u8; 1] = [0x00];

/// The tag an applier's effect carries in its 0xD4 f1 (the 49 adds of
/// `basic_attack_effect_snare`, `iceshards_npc_effect_stun` and `freezeblast_effect_damage`, the
/// passive's and the 27 lava converters).
pub(crate) const TRANSIENT_TAG: &str = "transient";

/// `SetHitInvincibility`'s parameter: a uint 2, whoever hit. The client opens
/// its hit window from it (`FUN_1408c2380`); what 2 means is unknown.
pub(crate) const HIT_INVINCIBILITY: u64 = 2;

pub use libretrv_world::PLAYER_TEAM;

/// Why a body here is never refused.
const IN_SCHEMA: &str = "the body's fields are in the component schema, of their types";

/// An id's eight bytes as the schema's int64.
fn signed(id: u64) -> i64 {
    id as i64
}

/// The fuel component: f1 the pools by fuel type (registry index 230).
pub(crate) const FUEL_COMPONENT: u64 = 0x1CC;

/// A pool as 0x1CC holds it: in the map of field `map`, by fuel type, its amount and the world
/// clock's seconds of its last change, each left out when `None`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelEntry {
    /// 0 or 1 ([`libretrv_content::tables::FuelDef::map`]).
    pub map: u64,
    /// The fuel type.
    pub kind: u32,
    /// f0.
    pub amount: Option<f32>,
    /// f1.
    pub at: Option<f64>,
}

/// 0x1CC f1's object of `entries`: a map whole, or patched in place.
fn fuel_pools(entries: &[FuelEntry], whole: bool) -> Val {
    let pool = |entry: &FuelEntry| {
        let amount = entry.amount.map(|amount| (0, Val::F32(amount)));
        let fields = amount
            .into_iter()
            .chain(entry.at.map(|at| (1, Val::F64(at))));
        let pool = fields.fold(Obj::new(), |pool, (num, value)| pool.with(num, value));
        (u64::from(entry.kind), Val::Obj(pool))
    };
    let form = if whole { Val::Map } else { Val::Entries };
    let mut maps = Obj::new();
    for map in [0, 1] {
        let held: Vec<(u64, Val)> = entries.iter().filter(|e| e.map == map).map(pool).collect();
        if !held.is_empty() {
            maps = maps.with(map, form(held));
        }
    }
    Val::Obj(maps)
}

/// `OnFuelChanged {0: entity, 1: (uint type, f32 old, f32 new), 4: 230}`.
#[must_use]
pub fn on_fuel_changed(entity: u64, kind: u32, old: f32, new: f32) -> RawMessage {
    action_event(
        entity,
        net_event::ON_FUEL_CHANGED,
        &[
            Param::Uint(u64::from(kind)),
            Param::F32(old),
            Param::F32(new),
        ],
        net_event::FUEL_COMPONENT_ID,
    )
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <0x194> <0x1CC>}` of `entries`, each patched in place,
/// after `bar`. That is the bar's change of the count a flask fed by them shows, when there is one
/// (module docs; seen, the 0x194 before the 0x1CC in every drink's update).
pub fn fuel_update(
    entity: u64,
    entries: &[FuelEntry],
    bar: Option<Vec<u8>>,
) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(FUEL_COMPONENT)?;
    delta.set(1, fuel_pools(entries, false))?;
    let mut run = UpdateBuilder::new();
    if let Some(bar) = bar {
        run.push_raw(0x194, bar);
    }
    run.push_delta(&delta);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// 0x1CC whole with `entries`, as an entity's spawn carries its pools.
pub fn fuel_body(entries: &[FuelEntry]) -> Result<Body, BuildError> {
    let mut body = Body::new(FUEL_COMPONENT)?;
    body.set(1, fuel_pools(entries, true))?;
    Ok(body)
}

/// `SetCombatEnergyLocal {0: own, 1: (int energy), 4: 1}`: the owner's current energy, the
/// integer the authority holds after each change (`FUN_1408c2030` sends only when it changes,
/// read by `FUN_1408c1760`).
#[must_use]
pub fn set_combat_energy_local(own: u64, energy: i64) -> RawMessage {
    action_event(
        own,
        net_event::SET_COMBAT_ENERGY_LOCAL,
        &[Param::Int(energy)],
        HEALTH_COMPONENT_ID,
    )
}

/// `SetNChargeLocal {0: own, 1: (int ncharge), 4: 1}`: an explorer's N-Charge, the integer the
/// authority holds after each change (`FUN_1408c2470` sends only when it changes).
#[must_use]
pub fn set_ncharge_local(own: u64, ncharge: i64) -> RawMessage {
    action_event(
        own,
        net_event::SET_NCHARGE_LOCAL,
        &[Param::Int(ncharge)],
        HEALTH_COMPONENT_ID,
    )
}

/// One cooldown as 0x112 f2's entry holds it (the entry's reader `FUN_14065d3e0` against
/// the writes of `FUN_14065ca10`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CooldownEntry<'a> {
    /// The item's prefab path, f0 and the entry's key.
    pub path: &'a str,
    /// The cooldown's duration in seconds, f2.
    pub duration: f64,
    /// The ready VFX, f3; empty for none.
    pub vfx: &'a str,
    /// The ready sound, f4; empty for none.
    pub sound: &'a str,
    /// The time left in seconds, f5: a bare op 1 would reset it to its default -1 and end the
    /// client's own cooldown, so a start always sends it.
    pub remaining: f64,
    /// The charges left, f6.
    pub charges: i64,
    /// The maximum charges, f7.
    pub max_charges: i64,
    /// Whether cooldown reduction leaves it alone, f8 (the item's tag `nocooldownreduction`).
    pub no_reduction: bool,
}

/// A change of one cooldown in 0x112 f2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CooldownChange<'a> {
    /// A cooldown started: op 1 with the whole entry.
    Started(CooldownEntry<'a>),
    /// A running cooldown's time left: op 2 with f5, and f6 when a charge came back (seen in
    /// the owner's sync, about once a second while a cooldown ran).
    Remaining {
        /// The item's prefab path, the key.
        path: &'a str,
        /// The time left in seconds.
        remaining: f64,
        /// The charges left, when they changed.
        charges: Option<i64>,
    },
    /// A cooldown ended: op 3.
    Removed(&'a str),
}

/// The entry of a started cooldown: f0, f2 and f5 to f7 always, f3 and f4 when not empty, f8 when
/// set; an empty f4 is left out.
fn cooldown_entry(entry: &CooldownEntry<'_>) -> Val {
    let mut obj = Obj::new()
        .with(0, Val::Str(entry.path.to_owned()))
        .with(2, Val::F64(entry.duration));
    if !entry.vfx.is_empty() {
        obj = obj.with(3, Val::Str(entry.vfx.to_owned()));
    }
    if !entry.sound.is_empty() {
        obj = obj.with(4, Val::Str(entry.sound.to_owned()));
    }
    obj = obj
        .with(5, Val::F64(entry.remaining))
        .with(6, Val::Int(entry.charges))
        .with(7, Val::Int(entry.max_charges));
    if entry.no_reduction {
        obj = obj.with(8, Val::Bool(true));
    }
    Val::Obj(obj)
}

/// The delta of 0x112 that `changes` make, the map holding `size` cooldowns after them: f2's
/// entries by path in the op-byte form of a string map. A path takes one change: a
/// later change of the same path replaces an earlier one.
#[must_use]
fn cooldowns_delta(changes: &[CooldownChange<'_>], size: u64) -> Delta {
    let mut delta = Delta::new(COOLDOWNS_COMPONENT).expect(IN_SCHEMA);
    for change in changes {
        match change {
            CooldownChange::Started(entry) => {
                delta.insert_named_entry(2, entry.path, cooldown_entry(entry))
            }
            CooldownChange::Remaining {
                path,
                remaining,
                charges,
            } => {
                let mut entry = Obj::new().with(5, Val::F64(*remaining));
                if let Some(charges) = charges {
                    entry = entry.with(6, Val::Int(*charges));
                }
                delta.patch_named_entry(2, path, Val::Obj(entry))
            }
            CooldownChange::Removed(path) => delta.remove_named_entry(2, path),
        }
        .expect(IN_SCHEMA);
    }
    delta.map_count(2, size).expect(IN_SCHEMA);
    delta
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: <0x112>}` of [`cooldowns_delta`], to the owner alone (0x112
/// f2 is owner-only, its flags). The official server sends them a median 1.052 s apart while a
/// cooldown runs, as ops 1, 2 and 3.
#[must_use]
pub fn cooldowns_update(own: u64, changes: &[CooldownChange<'_>], size: u64) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_delta(&cooldowns_delta(changes, size));
    entity_update(own, &[run.bytes()])
}

/// One of the holder's three effect maps, 0x102 f0, f1 and f2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectMap {
    /// Field 0: probably where a hit's f16 put its effect (`icicledrop_effect_snare`,
    /// `freezeblast_effect_stun`).
    F0,
    /// Field 1: probably where an applier's effect went (the iceshards stun and snare,
    /// `freezeblast_effect_damage`, `iceward_effect_shield`, the passive's effect).
    F1,
    /// Field 2 (unknown use).
    F2,
}

impl EffectMap {
    /// The map's field number.
    #[must_use]
    pub const fn field(self) -> u64 {
        match self {
            Self::F0 => 0,
            Self::F1 => 1,
            Self::F2 => 2,
        }
    }
}

/// Whose an effect is, as the 0x0C over its prefab holds it: {f0 the caster, f1 the team, f2 the
/// entity it came from}. It's set when one of them is non-zero (`FUN_1406c20d0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allegiance {
    /// The caster, f0.
    pub caster: u64,
    /// The team, f1.
    pub team: i64,
    /// The entity the effect came from, f2: the caster for what a hit or an ability applied, the
    /// holder for an effect an entity applied to itself at its birth (the converter, through its
    /// 0x140).
    pub origin: u64,
}

/// An effect added to a holder's map, as a prefab reference with its overrides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectAdd<'a> {
    /// The effect's id: the map key and the prefab reference's id (the same in every
    /// add of the ice mage's effects, the 79 in updates and the 27 held from birth).
    pub id: u64,
    /// The effect's prefab path, short form (`abilities/icemage/basic_attack_effect_snare`).
    pub prefab: &'a str,
    /// The wire id of the prefab's effect component (0x110, 0x138, 0x1E4, 0x106, ...), which the
    /// overrides of section 0 go into.
    pub component: u64,
    /// The holder, the effect component's f0: the updated entity in adds, the spawned
    /// one in those held from birth.
    pub holder: u64,
    /// The source, its f1: for iceward the ability item, for a hit's an id of the server's own;
    /// `None` leaves it out, as every f0 add of the capture did.
    pub source: Option<u64>,
    /// The world clock at the start in seconds, its f5.
    pub start: f64,
    /// The next tick's world clock of a damage over time (0x138 s1 f7, the start + 0.5);
    /// `None` for any other kind.
    pub next_tick: Option<f64>,
    /// A slot swap's s1.f10, the slot type its picker played before it (18 on
    /// `shadow_flip_effect_swap`); `None`
    /// leaves the prefab's.
    pub swapped_from: Option<i64>,
    /// A grapple's attach's s1.f1, the slot types it holds (19 alone); empty
    /// leaves it out.
    pub slot_types: &'a [i64],
    /// Whether 0xD4 f1 carries `transient`.
    pub transient: bool,
    /// Whose it is, the 0x0C over it; `None` leaves 0x0C out.
    pub caster: Option<Allegiance>,
    /// A no-ride's s1.f0 in its player's own copy: it rode at the start, so its client mounts again
    /// at the end (`FUN_14066f9b0`, `FUN_14066fa30`); `false` leaves it out.
    pub rode: bool,
    /// A polymorph's s1.f16, the prefab whose whole look it copies (`FUN_14072add0`); `None`
    /// leaves the prefab's.
    pub look_of: Option<&'a str>,
    /// A 0x156's s1.f3, its size factor; `None` leaves the prefab's.
    pub factor: Option<f32>,
    /// A conveyance form's cooldown effect's s0 over its prefab's; `None` leaves the prefab's.
    pub shown: Option<EffectShown<'a>>,
}

/// What a conveyance form's cooldown effect shows over its prefab's
/// (`crate::world::host::forms`): s0 f4, its duration, f16, its HUD icon, and f23, its name
/// key. These are the effect base's fields. An install effect with an icon holds its name key
/// in f23 and its description key in f2
/// (`abilities/spirittank/passive_effect_show_cooldown_effect`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectShown<'a> {
    /// f4, seconds.
    pub duration: f32,
    /// f16; `None` leaves the prefab's.
    pub icon: Option<&'a str>,
    /// f23; `None` leaves the prefab's.
    pub name: Option<&'a str>,
}

/// A copy of an effect refreshed in place: op 2, patching the effect component (f1 and f5
/// in f1's map, f5 alone in f0's). A damage over time's s1 hits its refresh grew, each
/// read into the client's. An object in a delta is assumed to be read in place, as an
/// element is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectRefresh<'a> {
    /// The effect's id, the key.
    pub id: u64,
    /// The wire id of its effect component.
    pub component: u64,
    /// The new source, f1; `None` leaves it as it was.
    pub source: Option<u64>,
    /// The world clock of the refresh, f5.
    pub start: f64,
    /// The hits it grew.
    pub grown: &'a [GrownHit],
}

/// A change of one effect in one map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EffectChange<'a> {
    /// Op 1: the effect added.
    Added(EffectAdd<'a>),
    /// Op 2: the effect refreshed.
    Refreshed(EffectRefresh<'a>),
    /// Op 3: the effect of this id removed.
    Removed(u64),
    /// Op 2 with no component: a delve trigger's first activation, custom_raw `0100`.
    Marked(u64),
}

/// The changes of one of a holder's effect maps, and the map's size after them (the count of the
/// element tag, seen as the size in every 0x102 update).
#[derive(Debug, Clone, PartialEq)]
pub struct EffectMapChange<'a> {
    /// Which map.
    pub map: EffectMap,
    /// Its changes, in order.
    pub changes: Vec<EffectChange<'a>>,
    /// How many effects it holds after them.
    pub size: u64,
}

/// The body of an added effect's own component.
fn effect_body(add: &EffectAdd<'_>) -> Result<Vec<u8>, BuildError> {
    let mut effect = Body::new(add.component)?;
    effect.set_in(0, 0, Val::I64(signed(add.holder)))?;
    if let Some(source) = add.source {
        effect.set_in(0, 1, Val::I64(signed(source)))?;
    }
    effect.set_in(0, 5, Val::F64(add.start))?;
    if let Some(shown) = add.shown {
        effect.set_in(0, 4, Val::F32(shown.duration))?;
        if let Some(icon) = shown.icon {
            effect.set_in(0, 16, Val::Str(icon.to_owned()))?;
        }
        if let Some(name) = shown.name {
            effect.set_in(0, 23, Val::Str(name.to_owned()))?;
        }
    }
    if let Some(next) = add.next_tick {
        effect.set_in(1, 7, Val::F64(next))?;
    }
    if let Some(swapped_from) = add.swapped_from {
        effect.set_in(1, 10, Val::Int(swapped_from))?;
    }
    if add.rode {
        effect.set_in(1, 0, Val::Bool(true))?;
    }
    if let Some(look) = add.look_of {
        effect.set_in(1, 16, Val::Str(look.to_owned()))?;
    }
    if let Some(factor) = add.factor {
        effect.set_in(1, 3, Val::F32(factor))?;
    }
    if !add.slot_types.is_empty() {
        let slot_types = add.slot_types.iter().map(|&slot| Val::Int(slot)).collect();
        effect.set_in(1, 1, Val::List(slot_types))?;
    }
    Ok(effect.encode())
}

/// The overrides of an added effect, in the official order: the effect component, 0xD4, 0x0C;
/// a 0x224, which has no effect base, none of its own.
fn effect_overrides(add: &EffectAdd<'_>) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
    let mut out = Vec::new();
    if add.component != EQUIPMENT_ABILITY_COMPONENT {
        out.push((add.component, effect_body(add)?));
    }
    if add.transient {
        let mut tags = Body::new(wires::TAGS)?;
        tags.set(1, Val::List(vec![Val::Str(TRANSIENT_TAG.to_owned())]))?;
        out.push((wires::TAGS, tags.encode()));
    }
    if let Some(Allegiance {
        caster,
        team,
        origin,
    }) = add.caster
    {
        let mut owner = Body::new(wires::TEAM)?;
        owner
            .set(0, Val::I64(signed(caster)))?
            .set(1, Val::I64(team))?
            .set(2, Val::I64(signed(origin)))?;
        out.push((wires::TEAM, owner.encode()));
    }
    Ok(out)
}

/// An effect map's entry of an added effect: {f0 the prefab reference} (f1, the string,
/// left out in every add, 79 in updates and 27 held from birth).
fn effect_entry(add: &EffectAdd<'_>) -> Result<Val, BuildError> {
    Ok(Val::Obj(Obj::new().with(
        0,
        Val::prefab_with(add.prefab, signed(add.id), effect_overrides(add)?),
    )))
}

/// An effect map's entry of a refresh: {f0 a patch of the effect it holds}.
fn refresh_entry(refresh: &EffectRefresh<'_>) -> Result<Val, BuildError> {
    let mut effect = Body::new(refresh.component)?;
    if let Some(source) = refresh.source {
        effect.set_in(0, 1, Val::I64(signed(source)))?;
    }
    effect.set_in(0, 5, Val::F64(refresh.start))?;
    for grown in refresh.grown {
        let factor = grown.factor.map(|factor| (12, Val::F32(factor)));
        let flat = grown.flat.map(|flat| (32, Val::I64(flat)));
        let hit = (factor.into_iter().chain(flat)).fold(Obj::new(), |hit, (k, v)| hit.with(k, v));
        effect.set_in(1, grown.hit, Val::Obj(hit))?;
    }
    Ok(Val::Obj(Obj::new().with(
        0,
        Val::Patch {
            changes: vec![(refresh.component, effect.encode())],
        },
    )))
}

/// The delta of 0x102 that `maps` make: each map's entries by effect id in the op-byte form of a
/// big map, and its size.
pub fn effects_delta(maps: &[EffectMapChange<'_>]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(EFFECTS_COMPONENT)?;
    for map in maps {
        let num = map.map.field();
        for change in &map.changes {
            match change {
                EffectChange::Added(add) => delta.insert_entry(num, add.id, effect_entry(add)?)?,
                EffectChange::Refreshed(refresh) => {
                    delta.patch_entry(num, refresh.id, refresh_entry(refresh)?)?
                }
                EffectChange::Removed(id) => delta.remove_entry(num, *id)?,
                EffectChange::Marked(id) => {
                    let patch = Val::Patch {
                        changes: Vec::new(),
                    };
                    delta.patch_entry(num, *id, Val::Obj(Obj::new().with(0, patch)))?
                }
            };
        }
        delta.map_count(num, map.size)?;
    }
    Ok(delta)
}

/// `WORLD_ENTITY_UPDATE {0: holder, 1: <0x102>}` of [`effects_delta`], to everyone who sees the
/// holder.
pub fn effects_update(holder: u64, maps: &[EffectMapChange<'_>]) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    run.push_delta(&effects_delta(maps)?);
    Ok(entity_update(holder, &[run.bytes()]))
}

/// `ReceiveEffectRPC {0: holder, 1: (i64 effect, "ResetActivationTime", int index, "\0"), 4: 129}`:
/// the refresh of the effect `effect`, whose effect component is `component` (its index is half
/// its wire id, 136 for 0x110).
#[must_use]
pub fn effect_refresh_rpc(holder: u64, effect: u64, component: u64) -> RawMessage {
    effect_rpc(holder, effect, (RESET_ACTIVATION_TIME, component), &[])
}

/// `ReceiveEffectRPC {0: holder, 1: (i64 effect, rpc, int index, string (params) * 00), 4: 129}`:
/// the effect RPC `rpc` of `effect`, its effect component `component` (its index half its wire
/// id). The payload is the event's parameter list `params` and a closing 00, one 00 for none
/// (`FUN_14074aca0`; seen).
pub(crate) fn effect_rpc(
    holder: u64,
    effect: u64,
    (rpc, component): (&str, u64),
    params: &[Param],
) -> RawMessage {
    let mut payload = net_event::encode_params(params);
    payload.extend(EMPTY_RPC_PAYLOAD);
    action_event(
        holder,
        net_event::RECEIVE_EFFECT_RPC,
        &[
            Param::Int64(signed(effect)),
            Param::text(rpc),
            Param::Int(signed(component / 2)),
            Param::text(payload),
        ],
        EFFECTS_COMPONENT_ID,
    )
}

/// One stat modifier in an entity's 0x0E f1, the form of a mob's sheet and of an effect's mods.
/// It's an effect's mod, a stun's `stuneffect`, a cast's slow or a mob's walking slow, on mobs and
/// on the player's own entity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModifierEntry<'a> {
    /// The entry's key in the map.
    pub key: u64,
    /// The stat, `ModData` f0 (8 MovementSpeed, 1 SpellDamage, ...).
    pub stat: i64,
    /// The operation, f1 (1 Add, 4 Multiply, ...).
    pub op: i64,
    /// The amount, f2.
    pub amount: f32,
    /// The label, f3; empty for none (a cast's slow has none, seen).
    pub label: &'a str,
    /// The source entity, f4, an id's eight bytes as the schema's int64 (`id as i64`). It
    /// is the effect, the item, or the holder (iceward's mods the shield, the cast slow
    /// the item, the snare the holder). Or it is [`super::NO_SOURCE`] for none (the
    /// `npcmovement` slow's, seen).
    pub source: i64,
    /// The flags, f5: [`DEFAULT_MODIFIER_FLAGS`] for every effect's mod (none of the
    /// 100 entries of the ice mage's effects carried f5), 51 for the `npcmovement` slow
    /// (meaning unknown).
    pub flags: i64,
}

/// `ModData` f5's default, the flags of a modifier that sets none (the class's default 3 in
/// the component schema).
const DEFAULT_MODIFIER_FLAGS: i64 = 3;

/// A modifier as the map's entry, as the official server wrote them. f0 to f3 and f5 are each
/// left out at the class's default (0, 0, 0.0, empty and 3), and f4 is the source. f6 to f8
/// stay at the class's defaults.
#[must_use]
pub fn modifier_entry(entry: &ModifierEntry<'_>) -> Val {
    let mut obj = Obj::new();
    if entry.stat != 0 {
        obj = obj.with(0, Val::Int(entry.stat));
    }
    if entry.op != 0 {
        obj = obj.with(1, Val::Int(entry.op));
    }
    if entry.amount != 0.0 {
        obj = obj.with(2, Val::F32(entry.amount));
    }
    if !entry.label.is_empty() {
        obj = obj.with(3, Val::Str(entry.label.to_owned()));
    }
    obj = obj.with(4, Val::I64(entry.source));
    if entry.flags != DEFAULT_MODIFIER_FLAGS {
        obj = obj.with(5, Val::Int(entry.flags));
    }
    Val::Obj(obj)
}

/// The delta of 0x0E that removes the entries `removed` and adds `added`, the map holding `size`
/// modifiers after it. It is for a mob's whole sheet and a player's effect mods. A change of the
/// player's sheet with its other modifiers goes as [`super::stats_delta_sourced`].
#[must_use]
fn modifiers_delta(added: &[ModifierEntry<'_>], removed: &[u64], size: u64) -> Delta {
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    for key in removed {
        stats.remove_entry(1, *key).expect(IN_SCHEMA);
    }
    for entry in added {
        stats
            .insert_entry(1, entry.key, modifier_entry(entry))
            .expect(IN_SCHEMA);
    }
    stats.map_count(1, size).expect(IN_SCHEMA);
    stats
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <0x0E>}` of [`modifiers_delta`], to everyone who sees the
/// entity (0x0E f1 is not owner-only, its flags). A mob's slows go as [`super::mob_pace`] and
/// [`super::mob_cast`], with the sheet's count.
#[must_use]
pub fn modifiers_update(
    entity: u64,
    added: &[ModifierEntry<'_>],
    removed: &[u64],
    size: u64,
) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_delta(&modifiers_delta(added, removed, size));
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x56 {17: flags}>}`: the mob's AI flags as they now stand,
/// in an update of their own.
#[must_use]
pub fn mob_ai_flags(mob: u64, flags: i64) -> RawMessage {
    let mut ai = Body::new(wires::AI).expect(IN_SCHEMA);
    ai.set(17, Val::Int(flags)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&ai);
    entity_update(mob, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x16 {0: slot `slot` of `slots`: {0: <item changed in place:
/// component {s1 group: {2: item}}>}}>}`, with `(slot, slots)` and `(component, group)`. It is a
/// mob's first use of a slot, its `ModDataGroup` taking the item's own id as its source (module
/// docs).
#[must_use]
pub fn slot_touch(
    mob: u64,
    (slot, slots): (u64, u64),
    item: u64,
    (component, group): (u64, u64),
) -> RawMessage {
    let mut used = Body::new(component).expect(IN_SCHEMA);
    let source = Obj::new().with(2, Val::I64(signed(item)));
    used.set_in(1, group, Val::Obj(source)).expect(IN_SCHEMA);
    let changes = vec![(component, used.encode())];
    let touched = Obj::new().with(0, Val::Patch { changes });
    let mut items = Delta::new(wires::ABILITY_SLOTS).expect(IN_SCHEMA);
    items
        .set_index(0, slots, slot, Val::Obj(touched))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&items);
    entity_update(mob, &[run.bytes()])
}

/// `DamageReceived {0: target, 1: (int 0, i64 attacker, i64 named, int flags), 4: 1}`: a hit of
/// an effect, `named` the target when `names_holder`, else 0. The 0x138 path `FUN_1406699a0`
/// sets flags bit 0 and rec+0x38, and while it's 0 the target gets [`set_hit_invincibility`].
#[must_use]
pub fn effect_damage_received(
    target: u64,
    attacker: u64,
    names_holder: bool,
    flags: i64,
) -> RawMessage {
    action_event(
        target,
        net_event::DAMAGE_RECEIVED,
        &[
            Param::Int(0),
            Param::Int64(signed(attacker)),
            Param::Int64(if names_holder { signed(target) } else { 0 }),
            Param::Int(flags),
        ],
        HEALTH_COMPONENT_ID,
    )
}

/// `SetHitInvincibility {0: target, 1: (uint 2), 4: 1}`: the target's hit window after an
/// effect's hit, which the authority opens when rec+0x38 is 0 (`FUN_1408c2380`; how long on a
/// mob is unknown; seen 66 in this form).
#[must_use]
pub fn set_hit_invincibility(target: u64) -> RawMessage {
    action_event(
        target,
        net_event::SET_HIT_INVINCIBILITY,
        &[Param::Uint(HIT_INVINCIBILITY)],
        HEALTH_COMPONENT_ID,
    )
}

/// `OnDamageDealt {0: dealer, 1: (i64 target, i64 0), 4: 1}` alone, to the dealer's player: a hit
/// that took no health, such as a damage over time's end (0x138's f12 0) or one the shield
/// clamped to nothing.
#[must_use]
pub fn nothing_dealt(dealer: u64, target: u64) -> RawMessage {
    on_damage_dealt(dealer, target, 0)
}

/// `ReceiveEffectRPC {0: holder, 1: (i64 modifier, "OnDamageModified", int 261, "\0"), 4: 129}`,
/// to every client: the damage modifier `modifier` of `holder` scaled a hit (`FUN_1406f89d0`,
/// `FUN_1406f85c0`). The name is a guess.
#[must_use]
pub fn on_damage_modified(holder: u64, modifier: u64) -> RawMessage {
    let rpc = (net_event::ON_DAMAGE_MODIFIED, DAMAGE_MODIFIER_COMPONENT);
    effect_rpc(holder, modifier, rpc, &[])
}

/// A model an ability entity shows: a blueprint and its parts' float. Every icicle has one,
/// the blueprint from the caster's look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model<'a> {
    /// The blueprint path: 0x4A f0 and 0x178 f4.
    pub blueprint: &'a str,
    /// 0x178 f5, a float of default 1/12, probably a scale of the attached parts. The
    /// entity's own scale is 0x2E f4, [`AbilityEntitySpawn::scale`].
    pub scale: f32,
}

/// The stats an ability entity takes from its caster (0x11A's inheritance).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InheritedStats<'a> {
    /// Every base stat, 0x0E f0 whole (the explosions and the icicle, 47 values, the
    /// client's base array but at the listed stats).
    All(&'a [f32; STAT_COUNT]),
    /// The stats named, by stat index, each set in place (as on the impact entity).
    Some(&'a [(u64, f32)]),
}

/// An entity an ability spawns that no client predicts: an icicle, an explosion, an impact
/// entity (the 0x146 spawn slots return 0 on the client).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbilityEntitySpawn<'a> {
    /// Its id.
    pub entity: u64,
    /// Its prefab path, short form, `WORLD_SPAWN_ENTITY` field 2.
    pub prefab: &'a str,
    /// Where it is, 0x2E f0 (and the spawn's cell).
    pub position: [f32; 3],
    /// Its rotation, 0x2E f6: [`yaw_quaternion`]'s but where its spawner's 0x146 f8 turns it
    /// ([`libretrv_world::ability_entities::spawn_rotation`]). Or where an impact of 0xAE f15
    /// or f24 is set whole ([`libretrv_world::ability_entities::AbilityEntityView::rotation`]).
    /// `None` leaves it out, as on some iceshards explosions. Official rotations turn about y
    /// alone.
    pub rotation: Option<[f32; 4]>,
    /// For what flies (an icicle), the world clock of its start, 0xAE f1; `None` leaves 0xAE out.
    pub world_time: Option<f64>,
    /// Its velocity, 0x2E f1, for what a spawn threw (Mini Bloom's seed, S1); `None`
    /// leaves it out.
    pub velocity: Option<[f32; 3]>,
    /// The model it shows, 0x4A and 0x178; `None` leaves them out.
    pub model: Option<Model<'a>>,
    /// Its caster, 0x0C f0.
    pub caster: u64,
    /// Its team, 0x0C f1, where it differs from its prefab's (Mini Bloom's seed, S1);
    /// `None` leaves it out.
    pub team: Option<i64>,
    /// The entity it came from, 0x0C f2 (an explosion's mob or impact entity); `None`
    /// leaves it out.
    pub parent: Option<u64>,
    /// The caster's stats it carries, 0x0E f0; `None` leaves 0x0E out.
    pub stats: Option<InheritedStats<'a>>,
    /// A fuse's health, 0x02 f22, after 0x0C; `None` leaves 0x02 out.
    pub health: Option<f64>,
    /// The world clock of its birth, 0x162 f5, for one its prefab caps (14 cyclones);
    /// `None` leaves 0x162 out.
    pub capped_at: Option<f64>,
    /// The effects it holds from its birth, each in its map, 0x102 f0 or f1. The impact
    /// entity's lava converter is in f1. The Hydrakken pool's converter is in f0. Empty
    /// leaves 0x102 out.
    pub effects: &'a [(EffectMap, EffectAdd<'a>)],
    /// Its scale, 0x2E f4 (default 1), which its spawner sets right after the spawn: the icicle
    /// takes its 0x16E's f19 (the authority's step 4 of). It goes in an
    /// update after the spawn, as [`ability_entity_spawn`] says; `None` leaves it at the prefab's.
    pub scale: Option<f32>,
    /// Its collision mask, 0xAE f6 (default 0x40F), set with the scale: the icicle's 1, blocks
    /// only (the spawner sets it). `None` leaves it
    /// at the prefab's.
    pub mask: Option<i64>,
    /// Its life in seconds, 0xAE f2, in a trap's spawn; `None` leaves it at the prefab's.
    pub life: Option<f32>,
    /// Whether a trap cell spawned it, in the trap's form ([`ability_entity_spawn`]).
    pub trap: bool,
    /// A fishing pole's projectile's gravity, 0x2E f3, or a bobber's 0x206 f8 to f11; `None` leaves them
    /// at the prefab's.
    pub fishing: Option<FishingSpawn>,
    /// A trap's shot's gravity over its prefab's, 0x2E f3, from an aimed trap's entry; `None`
    /// leaves it at the prefab's. It's assumed to go in the spawn as its life and mask do.
    pub gravity: Option<f32>,
}

/// The 0x0E of an ability entity's inherited stats.
fn inherited_stats(stats: InheritedStats<'_>) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(wires::STATS)?;
    match stats {
        InheritedStats::All(values) => {
            delta.set(0, Val::List(values.iter().map(|v| Val::F32(*v)).collect()))?;
        }
        InheritedStats::Some(values) => {
            let count = STAT_COUNT as u64;
            for (stat, value) in values {
                delta.set_index(0, count, *stat, Val::F32(*value))?;
            }
        }
    }
    Ok(delta)
}

/// The messages of an ability entity's birth, in order, for one frame.
pub fn ability_entity_spawn(spawn: &AbilityEntitySpawn<'_>) -> Result<Vec<RawMessage>, BuildError> {
    let mut run = UpdateBuilder::new();
    let mut transform = Delta::new(wires::TRANSFORM)?;
    transform.set(0, Val::Floats(spawn.position.to_vec()))?;
    if let Some(velocity) = spawn.velocity {
        transform.set(1, Val::Floats(velocity.to_vec()))?;
    }
    if let Some(FishingSpawn::Projectile { gravity }) = spawn.fishing {
        transform.set(3, Val::F32(gravity))?;
    } else if let Some(gravity) = spawn.gravity.filter(|_| spawn.trap) {
        transform.set(3, Val::F32(gravity))?;
    }
    let unturned = yaw_quaternion(0.0);
    if let Some(rotation) = spawn.rotation.filter(|&r| !spawn.trap || r != unturned) {
        transform.set(6, Val::Floats(rotation.to_vec()))?;
    }
    run.push_delta(&transform);
    if let Some(world_time) = spawn.world_time {
        let mut projectile = Delta::new(wires::PROJECTILE)?;
        // 0xAE f1 never written by the client, sent by the official server in
        // every icicle spawn.
        projectile.set_observed(0, 1, Val::F32(world_time as f32))?;
        if let Some(life) = spawn.life.filter(|_| spawn.trap) {
            projectile.set(2, Val::F32(life))?;
        }
        if let Some(mask) = spawn.mask.filter(|_| spawn.trap) {
            projectile.set(6, Val::Int(mask))?;
        }
        run.push_delta(&projectile);
    }
    if let Some(model) = spawn.model {
        let mut blueprint = Delta::new(MODEL_COMPONENT)?;
        blueprint.set(0, Val::Str(model.blueprint.to_owned()))?;
        run.push_delta(&blueprint);
    }
    let mut team = Delta::new(wires::TEAM)?;
    if !spawn.trap {
        team.set(0, Val::I64(signed(spawn.caster)))?;
    }
    if let Some(number) = spawn.team {
        team.set(1, Val::I64(number))?;
    }
    if let Some(parent) = spawn.parent {
        team.set(2, Val::I64(signed(parent)))?;
    }
    if !team.is_empty() {
        run.push_delta(&team);
    }
    if let Some(health) = spawn.health {
        let mut body = Delta::new(wires::HEALTH)?;
        body.set(22, Val::F64(health))?;
        run.push_delta(&body);
    }
    if let Some(model) = spawn.model {
        let mut parts = Delta::new(PARTS_COMPONENT)?;
        parts
            .set(4, Val::Str(model.blueprint.to_owned()))?
            .set(5, Val::F32(model.scale))?;
        run.push_delta(&parts);
    }
    if let Some(FishingSpawn::Bobber { seeds, range }) = spawn.fishing {
        let mut bobber = Delta::new(BOBBER_COMPONENT)?;
        bobber
            .set(8, Val::Int(i64::from(seeds[0])))?
            .set(9, Val::Int(i64::from(seeds[1])))?
            .set(10, Val::F32(range[0]))?
            .set(11, Val::F32(range[1]))?;
        run.push_delta(&bobber);
    }
    if let Some(born) = spawn.capped_at {
        let mut cap = Delta::new(AREA_CAP_COMPONENT)?;
        cap.set(5, Val::F64(born))?;
        run.push_delta(&cap);
    }
    if let Some(stats) = spawn.stats {
        run.push_delta(&inherited_stats(stats)?);
    }
    if !spawn.effects.is_empty() {
        let held: Vec<EffectMapChange<'_>> = [EffectMap::F0, EffectMap::F1, EffectMap::F2]
            .into_iter()
            .filter_map(|map| {
                let changes: Vec<EffectChange<'_>> = (spawn.effects.iter())
                    .filter(|(of, _)| *of == map)
                    .map(|&(_, add)| EffectChange::Added(add))
                    .collect();
                let size = changes.len() as u64;
                (size > 0).then_some(EffectMapChange { map, changes, size })
            })
            .collect();
        run.push_delta(&effects_delta(&held)?);
    }
    let mut out = vec![object_spawn(
        spawn.entity,
        spawn.prefab,
        run.bytes(),
        spawn.position,
    )];
    // Anyone's but a trap's mask goes in the update after its spawn.
    let later = spawn.mask.filter(|_| !spawn.trap);
    if spawn.scale.is_some() || later.is_some() {
        let mut set = UpdateBuilder::new();
        if let Some(scale) = spawn.scale {
            let mut transform = Delta::new(wires::TRANSFORM)?;
            transform.set(4, Val::F32(scale))?;
            set.push_delta(&transform);
        }
        if let Some(mask) = later {
            let mut projectile = Delta::new(wires::PROJECTILE)?;
            projectile.set(6, Val::Int(mask))?;
            set.push_delta(&projectile);
        }
        out.push(entity_update(spawn.entity, &[set.bytes()]));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
