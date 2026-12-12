//! The wire forms of class abilities: energy, cooldowns, effects and their modifiers, the hit
//! events of an effect, and the entities an ability spawns.
//!
//! Every form here is the official server's, read off the ice mage's world connections of the
//! hub-world golden (`20261026T041406Z_hub-world`, from its class switch at 04:21:35 UTC): its
//! field sets, kinds and counts are in docs/research/abilities-icemage.md ("the note") sections 3.4
//! to 3.8, and
//! `git show b002672c:crates/trove-tools/tests/private_abilities.rs` checked each encoder's shape
//! against the golden; the counts below are that check's, over the ice mage's window from its
//! class switch on. The encoders take plain values (ids as `u64`, positions as `[f32; 3]`, paths
//! as `&str`) and the small structs below; libretrv-world decides what happens, and the world host's
//! encode table (`WorldHost::encode`) turns its events into these forms and picks the recipients
//! (note section 3.1: the owner alone gets energy, cooldowns and `OnDamageDealt`; everyone who sees
//! an entity gets its spawns, removals, 0x102 and 0x0E changes and its hit events).
//!
//! | Form | Encoder | Fields | Basis |
//! |---|---|---|---|
//! | fuel | [`on_fuel_changed`], [`fuel_update`] | `OnFuelChanged (uint type, f32 old, f32 new)`, field 4 230; 0x1CC f1, the pool's map, its entry patched in place (op 2) with the fields the change wrote | FACT the authority's notify `FUN_1406dc030`, mode 3, and the pool entry; OBSERVED 758 of 758 events in the goldens, the schema's (uint, float) a mis-read, and `ae01 ce01` before every shuriken entry, a 3 to 3 with its time alone, a switch's 0 to 0 with neither |
//! | energy set | [`set_combat_energy_local`] | `SetCombatEnergyLocal (int)`, field 4 1 | FACT the authority sends it at each change of the integer (`FUN_1408c2030`, note 3.4); OBSERVED 32 of 32 to the owner, field 4 1 |
//! | cooldown end | [`super::cooldown_complete`] | `CooldownComplete (path, vfx, sound)`, field 4 137 | FACT 0x112's handler plays the two (`FUN_14065c810`, note 1.1); OBSERVED 40 for the ice mage's items, iceward's 2 with both strings, the other 38 with two empty |
//! | cooldown entries | [`cooldowns_update`] | 0x112 f2, a string map by item path: op 1 a whole entry {f0 path, f2 duration, f3 vfx and f4 sound when not empty, f5 remaining, f6 charges left, f7 maximum, f8 when set}, op 2 {f5}, op 3; the count the map's size | FACT the entry's fields (`FUN_14065d3e0`, note 3.5); OBSERVED for the ice mage's items 19 op 1, f0 the key in all: after a use 14 {f0 f2 f5 f6 f7} and iceward's 2 with f3 and f4, the class switch's 3 {f0 f2 f4 f5 f6 f7} with f4 empty, which trvd leaves out (an op 1 starts from the class's defaults, where f4 is empty; FACT, encoding.md section 3.1); 79 op 2 {f5}; 25 op 3 |
//! | effects | [`effects_update`] | 0x102 f0, f1 or f2, a big map by effect id in the op-byte form: op 1 {f0 the effect as a prefab reference of that id, over it the effect component's section 0 {f0 holder, f1 source, f5 start}, 0x138's s1 f7, 0xD4 {f1 [`transient`]}, 0x0C {f0 caster, f1 team, f2 the entity it came from} when one is non-zero}, op 2 {f0 a patch of the effect component's f1 and f5}, op 3 | OBSERVED for the ice mage's effects 79 op 1 in updates: 27 in f0 without a source, 52 in f1 (51 with one, 50 `transient`, the passive's bare 0x1D2 without 0x0C), in the 78 with 0x0C {the ice mage, 1, the ice mage}; 27 held from their birth by the impact entities (the lava converter, 0x0C f2 its holder); in all the reference's id the key and f0 the holder; 48 op 2 (f0's {f5}, f1's {f1 f5}), 32 op 3 |
//! | effect refresh | [`effect_refresh_rpc`] | `ReceiveEffectRPC (i64 effect, "ResetActivationTime", int component index, "\0")`, field 4 129 | OBSERVED 729 of 729 on the ice mage's connection in this form, 633 in the frame of their patch (note 3.6); 48 for its own effects, index 136 |
//! | a damage modifier's cut | [`on_damage_modified`] | `ReceiveEffectRPC (i64 modifier, "OnDamageModified", int 261, "\0")` on its holder, field 4 129 | OBSERVED 103-463 capture, 252 of 252 hits the Dreadnought's shields cut; the name INFERRED by its length and index |
//! | modifiers | [`modifiers_update`] | 0x0E f1, the map of `ModData` by key: op 1 {f0 stat, f1 op, f2 amount, f3 label, f5 flags, each left out at its default, f4 source}, op 3; the count the map's size | OBSERVED 100 of the ice mage's on mobs (`stuneffect`, `icemagebasic`) and on the own player (iceward's four, the icicledrop cast slow): 52 {f0 to f4}, 26 {f0 f1 f3 f4}, 22 {f0 f1 f2 f4}; a mob's `npcmovement` slow {f0 to f5}, f4 −1 and f5 51 (s8-mob-motion section 3.3) |
//! | an effect's hit | [`effect_damage_received`], [`set_hit_invincibility`] | `DamageReceived (0, attacker, rec+0x38, flags)`, rec+0x38 the attacker when the effect's caster holds it itself, else 0, and while it is 0 `SetHitInvincibility (uint 2)`, both field 4 1 | FACT the 0x138 path sets flags bit 0 and rec+0x38 (`FUN_1406699a0`, note 3.8); OBSERVED 61 such hits (0, P, 0, 1) of the ice mage, each with a `SetHitInvincibility` on its target in the frame; 66 `SetHitInvincibility` in the window, the other 5 in frames without the ice mage's effect hit on their target; (0, X, 0, 3) twice from the `damage_shield` mob affix on the own player (note 4.4) |
//! | a mob's AI flags | [`mob_ai_flags`] | `WORLD_ENTITY_UPDATE {0: mob, 1: <0x56 {17: flags}>}`, in an update of its own: the word whole, 1 a key's `rotate_off`, 2 a stun, 8 a `norotate` prefab's | FACT `FUN_14079dda0` sets f17's 2 for a stun, replicated (0x56 f17 an int of flags 0xA0 in the component schema); OBSERVED f17 2 at 13 of 20 first hits of the iceshards stun, in the 0x56 delta of the hit's aggro (note 4.1); 1 and 0 at every Titan's `rotate_off` and `rotate_on` (the 103-463 capture of 2026-11-14) |
//! | a mob's first use of a slot | [`slot_touch`] | `WORLD_ENTITY_UPDATE {0: mob, 1: <0x16 {0: slot i of 16: {0: the item changed in place: <its use's component {s1 group: {2: the item}}>}}>}` | OBSERVED s8-mob-attacks section 2.2: 8 of 8 first uses, 0 of 2 repeats, a 0x6C's f19 and an 0xBA's f11; the 103-463 capture of 2026-11-14, 93 of 93 first uses |
//! | a hit that took nothing | [`nothing_dealt`] | `OnDamageDealt (target, 0)`, field 4 1, alone | FACT `DamageReceived` goes out only when health or energy was taken (note 3.8); OBSERVED 28 to the owner |
//! | a player's bullet | [`super::bullet_spawn_of`] | form A with f6 the owner and f7 the draw; 0x2E {f0 origin, f1 velocity, f6 rotation}, 0xAE {f1 clock, f2 life}, 0x0C {f0 owner, f1 1}, 0x28 {f0 true} | OBSERVED 112 of 112 `iceshards_bullet` spawns; f7 by the value rule, the 54 draws above `i64::MAX` as wire 2 and the 58 below as wire 3 |
//! | an ability entity | [`ability_entity_spawn`] | form A without f6 or f7: 0x2E {f0, f6}, 0xAE {f1} for what flies, 0x4A {f0} and 0x178 {f4, f5} for a model, 0x0C {f0 caster, f2 parent}, 0x0E f0 the inherited stats, 0x102 the effects it holds at its birth, each in its map; then an update {0x2E f4 scale, 0xAE f6 mask} where its spawner sets them | OBSERVED 108, 0x0C f0 the ice mage in all: 54 explosions, 27 icicles, 27 impact entities; each icicle's update in its spawn's frame, 0xAE f6 1 (27 of 27); the 103-463 capture of 2026-11-14, the Hydrakken's 32 pools with one entry in f0 |
//! | a trap's shot, flame or bomb | [`ability_entity_spawn`], [`AbilityEntitySpawn::trap`] | form A without f6 or f7: 0x2E {f0, f1, f6 but at turn 0}, 0xAE {f1 clock, f2 life, f6 mask} for what flies, 0x0C {f1} only for a team its prefab does not hold | OBSERVED in the 103-459 Boomeranger capture: 74 fireballs with 0xAE f2 3.0 and f6 0xB, no 0x0C but on the mortar's blasts |
//! | its removal | [`super::object_despawn`] | `WORLD_ENTITY_POSITION {0, 1 to 3 the cell}` | OBSERVED 220 of 220 removals of the bullets and ability entities |
//!
//! Which effect map holds what is INFERRED (note 3.6): an effect a hit's f16 applies lands in f0,
//! one an applier (0x5C, 0x10E) builds in f1; what f2 holds is UNKNOWN. The caller names the map.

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
/// (FACT, registry index 129; `FUN_1406c0fa0`, `FUN_1406bf3c0`; note section 3.6).
pub(crate) const EFFECTS_COMPONENT: u64 = 0x102;

/// The cooldowns component, whose f2 maps an item's path to its cooldown (FACT, registry index
/// 137; note section 3.5).
pub(crate) const COOLDOWNS_COMPONENT: u64 = 0x112;

/// The blueprint model component: f0 the model's blueprint (FACT `FUN_14020de10`).
pub(crate) const MODEL_COMPONENT: u64 = 0x4a;

/// The attached parts component: f4 a string and f5 a float of default 1/12 (FACT, its class;
/// what the client does with them is UNKNOWN). OBSERVED: every icicle carried the model's
/// blueprint in f4 and a float in f5 (27 of 27).
pub(crate) const PARTS_COMPONENT: u64 = 0x178;

/// The effect RPC a refresh sends: `ResetActivationTime` (OBSERVED, every `ReceiveEffectRPC` of
/// the golden; note section 3.6).
pub(crate) const RESET_ACTIVATION_TIME: &str = "ResetActivationTime";

/// The payload of `ResetActivationTime`: one byte, 00, the closing byte of an empty parameter
/// list (OBSERVED 729 of 729; the RPC payload form of note section 3.3).
pub(crate) const EMPTY_RPC_PAYLOAD: [u8; 1] = [0x00];

/// The tag an applier's effect carries in its 0xD4 f1 (OBSERVED: the 49 adds of
/// `basic_attack_effect_snare`, `iceshards_npc_effect_stun` and `freezeblast_effect_damage`, the
/// passive's and the 27 lava converters).
pub(crate) const TRANSIENT_TAG: &str = "transient";

/// `SetHitInvincibility`'s parameter: 2 (OBSERVED: a uint 2 in every one of the ice mage's
/// window, 66 of 66, whoever hit). The client opens its hit window from it (FACT
/// `FUN_1408c2380`); what 2 means is UNKNOWN.
pub(crate) const HIT_INVINCIBILITY: u64 = 2;

pub use libretrv_world::PLAYER_TEAM;

/// Why a body here is never refused.
const IN_SCHEMA: &str = "the body's fields are in the component schema, of their types";

/// An id's eight bytes as the schema's int64.
fn signed(id: u64) -> i64 {
    id as i64
}

/// The fuel component: f1 the pools by fuel type (FACT, registry index 230).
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

/// `OnFuelChanged {0: entity, 1: (uint type, f32 old, f32 new), 4: 230}` (module docs).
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
/// after `bar`, the bar's change of the count a flask fed by them shows, when there is one (module
/// docs; OBSERVED, the 0x194 before the 0x1CC in every drink's update).
///
/// # Errors
///
/// [`BuildError`] when the schema lacks the pool's fields, a bug here.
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
///
/// # Errors
///
/// As [`fuel_update`].
pub fn fuel_body(entries: &[FuelEntry]) -> Result<Body, BuildError> {
    let mut body = Body::new(FUEL_COMPONENT)?;
    body.set(1, fuel_pools(entries, true))?;
    Ok(body)
}

/// `SetCombatEnergyLocal {0: own, 1: (int energy), 4: 1}`: the owner's current energy, the
/// integer the authority holds after each change (FACT, `FUN_1408c2030` sends only when it changes,
/// read by `FUN_1408c1760`; OBSERVED 32 of 32, note section 3.4).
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
/// authority holds after each change (FACT, `FUN_1408c2470` sends only when it changes; exe.md
/// §3.1).
#[must_use]
pub fn set_ncharge_local(own: u64, ncharge: i64) -> RawMessage {
    action_event(
        own,
        net_event::SET_NCHARGE_LOCAL,
        &[Param::Int(ncharge)],
        HEALTH_COMPONENT_ID,
    )
}

/// One cooldown as 0x112 f2's entry holds it (FACT, the entry's reader `FUN_14065d3e0` against
/// the writes of `FUN_14065ca10`; note section 3.5).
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
    /// The time left in seconds, f5: a bare op 1 would reset it to its default −1 and end the
    /// client's own cooldown (INFERRED, note section 3.5), so a start always sends it.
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
    /// A running cooldown's time left: op 2 with f5, and f6 when a charge came back (OBSERVED in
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
/// set (OBSERVED for the ice mage's items, note section 3.5); an empty f4 is left out.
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
/// entries by path in the op-byte form of a string map (module docs). A path takes one change: a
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
/// f2 is owner-only, FACT its flags; OBSERVED 132 updates on the ice mage's connection, a median
/// of 1.052 s apart while a cooldown ran, as ops 1, 2 and 3; note section 3.5).
#[must_use]
pub fn cooldowns_update(own: u64, changes: &[CooldownChange<'_>], size: u64) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_delta(&cooldowns_delta(changes, size));
    entity_update(own, &[run.bytes()])
}

/// One of the holder's three effect maps, 0x102 f0, f1 and f2 (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectMap {
    /// Field 0: where a hit's f16 put its effect (INFERRED; OBSERVED `icicledrop_effect_snare`
    /// and `freezeblast_effect_stun`).
    F0,
    /// Field 1: where an applier's effect went (INFERRED; OBSERVED the iceshards stun and snare,
    /// `freezeblast_effect_damage`, `iceward_effect_shield`, the passive's effect).
    F1,
    /// Field 2 (UNKNOWN use).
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
/// entity it came from}, set when one of them is non-zero (FACT, `FUN_1406c20d0`; OBSERVED 78 of 78
/// and 27 of 27, note section 3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allegiance {
    /// The caster, f0.
    pub caster: u64,
    /// The team, f1.
    pub team: i64,
    /// The entity the effect came from, f2: the caster for what a hit or an ability applied, the
    /// holder for an effect an entity applied to itself at its birth (the converter, through its
    /// 0x140; note section 4.2).
    pub origin: u64,
}

/// An effect added to a holder's map, as a prefab reference with its overrides (note section 3.6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectAdd<'a> {
    /// The effect's id: the map key and the prefab reference's id (OBSERVED: the same in every
    /// add of the ice mage's effects, the 79 in updates and the 27 held from birth).
    pub id: u64,
    /// The effect's prefab path, short form (`abilities/icemage/basic_attack_effect_snare`).
    pub prefab: &'a str,
    /// The wire id of the prefab's effect component (0x110, 0x138, 0x1E4, 0x106, ...), which the
    /// overrides of section 0 go into.
    pub component: u64,
    /// The holder, the effect component's f0 (OBSERVED: the updated entity in 79 of 79 adds, the
    /// spawned one in the 27 held from birth).
    pub holder: u64,
    /// The source, its f1: for iceward the ability item, for a hit's an id of the server's own
    /// (OBSERVED, INFERRED meaning); `None` leaves it out, as every f0 add of the golden did.
    pub source: Option<u64>,
    /// The world clock at the start in seconds, its f5.
    pub start: f64,
    /// The next tick's world clock of a damage over time (0x138 s1 f7: OBSERVED the start + 0.5,
    /// 6 of 6); `None` for any other kind.
    pub next_tick: Option<f64>,
    /// A slot swap's s1.f10, the slot type its picker played before it (OBSERVED 18 on
    /// `shadow_flip_effect_swap`); `None`
    /// leaves the prefab's.
    pub swapped_from: Option<i64>,
    /// A grapple's attach's s1.f1, the slot types it holds (OBSERVED 19 alone, 4 of 4
    /// attaches); empty leaves it out.
    pub slot_types: &'a [i64],
    /// Whether 0xD4 f1 carries `transient` (OBSERVED for an applier's effects but iceward's).
    pub transient: bool,
    /// Whose it is, the 0x0C over it; `None` leaves 0x0C out.
    pub caster: Option<Allegiance>,
    /// A no-ride's s1.f0 in its player's own copy: it rode at the start, so its client mounts again
    /// at the end (FACT `FUN_14066f9b0`, `FUN_14066fa30`); `false` leaves it out.
    pub rode: bool,
    /// A polymorph's s1.f16, the prefab whose whole look it copies (FACT `FUN_14072add0`); `None`
    /// leaves the prefab's.
    pub look_of: Option<&'a str>,
    /// A 0x156's s1.f3, its size factor; `None` leaves the prefab's.
    pub factor: Option<f32>,
    /// A conveyance form's cooldown effect's s0 over its prefab's; `None` leaves the prefab's.
    pub shown: Option<EffectShown<'a>>,
}

/// What a conveyance form's cooldown effect shows over its prefab's
/// (`crate::world::host::forms`): s0 f4, its duration, f16, its HUD icon, and f23, its name key
/// (FACT, the effect base's fields: an install effect with an icon holds its name key in f23 and
/// its description key in f2, `abilities/spirittank/passive_effect_show_cooldown_effect`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectShown<'a> {
    /// f4, seconds.
    pub duration: f32,
    /// f16; `None` leaves the prefab's.
    pub icon: Option<&'a str>,
    /// f23; `None` leaves the prefab's.
    pub name: Option<&'a str>,
}

/// A copy of an effect refreshed in place: op 2, patching the effect component (OBSERVED: f1 and
/// f5 in f1's map, f5 alone in f0's; note section 3.6), and a damage over time's s1 hits its
/// refresh grew, each read into the client's (FACT; INFERRED
/// that an object in a delta is read in place, as an element is, encoding.md section 3.1).
/// [`effect_refresh_rpc`] goes with it.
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
    /// Op 2 with no component: a delve trigger's first activation, custom_raw `0100` (OBSERVED
    /// gap-2-10 §3).
    Marked(u64),
}

/// The changes of one of a holder's effect maps, and the map's size after them (the count of the
/// element tag, OBSERVED as the size in every 0x102 update).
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

/// The overrides of an added effect, in the official order: the effect component, 0xD4, 0x0C
/// (OBSERVED in every add of the golden); a 0x224, which has no effect base, none of its own
/// (OBSERVED, c1's add, 1 of 1).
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

/// An effect map's entry of an added effect: {f0 the prefab reference} (OBSERVED: f1, the string,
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
/// big map, and its size (module docs).
///
/// # Errors
///
/// [`BuildError`] when an effect's component lacks a field its form sets (section 0's f0, f1 or
/// f5, section 1's f7 for `next_tick`) or is not in the schema.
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
/// holder (OBSERVED on mobs and on the own player; note section 3.6).
///
/// # Errors
///
/// As [`effects_delta`].
pub fn effects_update(holder: u64, maps: &[EffectMapChange<'_>]) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    run.push_delta(&effects_delta(maps)?);
    Ok(entity_update(holder, &[run.bytes()]))
}

/// `ReceiveEffectRPC {0: holder, 1: (i64 effect, "ResetActivationTime", int index, "\0"), 4: 129}`:
/// the refresh of the effect `effect`, whose effect component is `component` (its index is half
/// its wire id, FACT: 136 for 0x110). OBSERVED: 729 of 729 on the ice mage's connection in this
/// form (note section 3.6).
#[must_use]
pub fn effect_refresh_rpc(holder: u64, effect: u64, component: u64) -> RawMessage {
    effect_rpc(holder, effect, (RESET_ACTIVATION_TIME, component), &[])
}

/// `ReceiveEffectRPC {0: holder, 1: (i64 effect, rpc, int index, string (params)·00), 4: 129}`:
/// the effect RPC `rpc` of `effect`, its effect component `component` (its index half its wire
/// id), the payload the event's parameter list `params` and a closing 00, one 00 for none (FACT
/// `FUN_14074aca0`; OBSERVED, note sections 3.3 and 3.6).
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

/// One stat modifier in an entity's 0x0E f1, the form of a mob's sheet and of an effect's mods: an
/// effect's mod, a stun's `stuneffect`, a cast's slow, a mob's walking slow (OBSERVED on mobs and
/// on the own player; note section 3.6, docs/research/s8-mob-motion.md section 3.3).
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
    /// The label, f3; empty for none (a cast's slow has none, OBSERVED).
    pub label: &'a str,
    /// The source entity, f4, an id's eight bytes as the schema's int64 (`id as i64`): the
    /// effect, the item, or the holder (OBSERVED: iceward's mods the shield, the cast slow the
    /// item, the snare the holder; note section 3.6), or [`super::NO_SOURCE`] for none (the
    /// `npcmovement` slow's, OBSERVED).
    pub source: i64,
    /// The flags, f5: [`DEFAULT_MODIFIER_FLAGS`] for every effect's mod (OBSERVED: none of the
    /// 100 entries of the ice mage's effects carried f5), 51 for the `npcmovement` slow
    /// (OBSERVED, s8-mob-motion section 3.3; meaning UNKNOWN).
    pub flags: i64,
}

/// `ModData` f5's default, the flags of a modifier that sets none (FACT, the class's default 3 in
/// the component schema).
const DEFAULT_MODIFIER_FLAGS: i64 = 3;

/// A modifier as the map's entry: f0 to f3 and f5 each left out at the class's default (0, 0,
/// 0.0, empty and 3) and f4 the source, as the official server wrote them (OBSERVED); f6 to f8 stay
/// at the class's defaults.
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
/// modifiers after it, for a mob's whole sheet and a player's effect mods (OBSERVED); a change of
/// the player's sheet with its other modifiers goes as [`super::stats_delta_sourced`].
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
/// entity (0x0E f1 is not owner-only, FACT its flags). A mob's slows go as [`super::mob_pace`] and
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
/// in an update of their own (module docs).
#[must_use]
pub fn mob_ai_flags(mob: u64, flags: i64) -> RawMessage {
    let mut ai = Body::new(wires::AI).expect(IN_SCHEMA);
    ai.set(17, Val::Int(flags)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&ai);
    entity_update(mob, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x16 {0: slot `slot` of `slots`: {0: <item changed in
/// place: component {s1 group: {2: item}}>}}>}`, with `(slot, slots)` and `(component, group)`:
/// a mob's first use of a slot, its `ModDataGroup` taking the item's own id as its source (module
/// docs). The 0x6C form is s8's bytes, `3e ae 10 <slot> 5e 12 01 00 6c 0e 1e ae 13 26 <item> 1e
/// 1e 1e 08 1e` (OBSERVED, s8-mob-attacks section 2.2).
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
/// an effect, `named` the target when `names_holder`, else 0 (FACT: the 0x138 path `FUN_1406699a0`
/// sets flags bit 0 and rec+0x38, and while it is 0 the target gets [`set_hit_invincibility`];
/// OBSERVED 61 of 61, note 3.8).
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
/// effect's hit, which the authority opens when rec+0x38 is 0 (FACT `FUN_1408c2380`; how long on a
/// mob is UNKNOWN; OBSERVED 66 in this form).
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
/// clamped to nothing. FACT: `DamageReceived` goes out only when health or energy was taken, so
/// no other event of the hit set does; OBSERVED 28 to the owner, 3 of 3 freezeblast ends among
/// them (note section 3.8).
#[must_use]
pub fn nothing_dealt(dealer: u64, target: u64) -> RawMessage {
    on_damage_dealt(dealer, target, 0)
}

/// `ReceiveEffectRPC {0: holder, 1: (i64 modifier, "OnDamageModified", int 261, "\0"), 4: 129}`,
/// to every client: the damage modifier `modifier` of `holder` scaled a hit (FACT `FUN_1406f89d0`,
/// `FUN_1406f85c0`; OBSERVED 103-463 capture, 252 of 252; the name INFERRED).
#[must_use]
pub fn on_damage_modified(holder: u64, modifier: u64) -> RawMessage {
    let rpc = (net_event::ON_DAMAGE_MODIFIED, DAMAGE_MODIFIER_COMPONENT);
    effect_rpc(holder, modifier, rpc, &[])
}

/// A model an ability entity shows: a blueprint and its parts' float (OBSERVED on every icicle,
/// the blueprint from the caster's look; note section 4.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model<'a> {
    /// The blueprint path: 0x4A f0 and 0x178 f4.
    pub blueprint: &'a str,
    /// 0x178 f5, a float of default 1/12 (FACT, the class). INFERRED a scale of the attached
    /// parts; the entity's own scale is 0x2E f4, [`AbilityEntitySpawn::scale`].
    pub scale: f32,
}

/// The stats an ability entity takes from its caster (0x11A's inheritance; note section 2.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InheritedStats<'a> {
    /// Every base stat, 0x0E f0 whole (OBSERVED: the explosions and the icicle, 47 values, the
    /// client's base array but at the listed stats).
    All(&'a [f32; STAT_COUNT]),
    /// The stats named, by stat index, each set in place in the 47 (OBSERVED: the impact entity,
    /// 3 of 47).
    Some(&'a [(u64, f32)]),
}

/// An entity an ability spawns that no client predicts: an icicle, an explosion, an impact
/// entity (FACT: the 0x146 spawn slots return 0 on the client; note section 3.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbilityEntitySpawn<'a> {
    /// Its id.
    pub entity: u64,
    /// Its prefab path, short form, `WORLD_SPAWN_ENTITY` field 2.
    pub prefab: &'a str,
    /// Where it is, 0x2E f0 (and the spawn's cell).
    pub position: [f32; 3],
    /// Its rotation, 0x2E f6: [`yaw_quaternion`]'s but where its spawner's 0x146 f8 turns it
    /// ([`libretrv_world::ability_entities::spawn_rotation`]) or an impact of 0xAE f15 or f24
    /// is set whole ([`libretrv_world::ability_entities::AbilityEntityView::rotation`]); `None`
    /// leaves it out (OBSERVED: 3 of 27 iceshards explosions had none; every rotation of the
    /// golden turned about y alone).
    pub rotation: Option<[f32; 4]>,
    /// For what flies (an icicle), the world clock of its start, 0xAE f1; `None` leaves 0xAE out.
    pub world_time: Option<f64>,
    /// Its velocity, 0x2E f1, for what a spawn threw (OBSERVED: Mini Bloom's seed, S1); `None`
    /// leaves it out.
    pub velocity: Option<[f32; 3]>,
    /// The model it shows, 0x4A and 0x178; `None` leaves them out.
    pub model: Option<Model<'a>>,
    /// Its caster, 0x0C f0 (OBSERVED: the ice mage, 108 of 108).
    pub caster: u64,
    /// Its team, 0x0C f1, where it differs from its prefab's (OBSERVED: Mini Bloom's seed, S1);
    /// `None` leaves it out.
    pub team: Option<i64>,
    /// The entity it came from, 0x0C f2 (OBSERVED: an explosion's mob or impact entity); `None`
    /// leaves it out.
    pub parent: Option<u64>,
    /// The caster's stats it carries, 0x0E f0; `None` leaves 0x0E out.
    pub stats: Option<InheritedStats<'a>>,
    /// A fuse's health, 0x02 f22 (OBSERVED 2 of 2, after 0x0C); `None` leaves 0x02 out.
    pub health: Option<f64>,
    /// The world clock of its birth, 0x162 f5, for one its prefab caps (OBSERVED: 14 cyclones);
    /// `None` leaves 0x162 out.
    pub capped_at: Option<f64>,
    /// The effects it holds from its birth, each in its map, 0x102 f0 or f1 (OBSERVED: the impact
    /// entity's lava converter in f1, 27 of 27; the 103-463 capture, the
    /// Hydrakken pool's converter in f0, 32 of 32); empty leaves 0x102 out.
    pub effects: &'a [(EffectMap, EffectAdd<'a>)],
    /// Its scale, 0x2E f4 (default 1), which its spawner sets right after the spawn: the icicle
    /// takes its 0x16E's f19 (FACT, the authority's step 4 of note section 4.2). It goes in an
    /// update after the spawn, as [`ability_entity_spawn`] says; `None` leaves it at the prefab's.
    pub scale: Option<f32>,
    /// Its collision mask, 0xAE f6 (default 0x40F), set with the scale: the icicle's 1, blocks
    /// only (FACT the spawner sets it; INFERRED its meaning; note section 4.2). `None` leaves it
    /// at the prefab's.
    pub mask: Option<i64>,
    /// Its life in seconds, 0xAE f2, in a trap's spawn; `None` leaves it at the prefab's.
    pub life: Option<f32>,
    /// Whether a trap cell spawned it, in the trap's form ([`ability_entity_spawn`]).
    pub trap: bool,
    /// A fishing pole's projectile's gravity, 0x2E f3, or a bobber's 0x206 f8 to f11; `None` leaves them
    /// at the prefab's.
    pub fishing: Option<FishingSpawn>,
    /// A trap's shot's gravity over its prefab's, 0x2E f3 (an aimed trap's entry's, INFERRED in the
    /// spawn as its life and mask are); `None` leaves it at the prefab's.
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

/// The messages of an ability entity's birth, in order, for one frame:
///
/// - `WORLD_SPAWN_ENTITY {0: entity, 1: overrides, 2: prefab, 3/4/5: cell}`, form A without f6 or
///   f7 (OBSERVED: 108 of 108; note section 3.7), the overrides in the icicle's order: 0x2E {f0
///   position, f1 velocity, f6 rotation}, 0xAE {f1 the clock}, 0x4A {f0 blueprint}, 0x0C {f0
///   caster, f1 team, f2 parent}, 0x02 {f22}, 0x178 {f4 blueprint, f5}, 0x162 {f5}, 0x0E f0, 0x102. The
///   client reads each body over its component whatever the order (FACT `FUN_1408c5f30`); the
///   official impact entity had 0x0E and 0x102 before 0x0C.
/// - when [`AbilityEntitySpawn::scale`] or [`AbilityEntitySpawn::mask`] is set,
///   `WORLD_ENTITY_UPDATE {0: entity, 1: <0x2E {f4 scale}, 0xAE {f6 mask}>}`: what the spawner
///   sets after the spawn (FACT, note section 4.2), as the official server sent it (OBSERVED:
///   every icicle, in its spawn's frame, 0x2E f4 0.5 and 0xAE f6 1, 27 of 27).
///
/// A trap's spawn ([`AbilityEntitySpawn::trap`]) carries its life and mask in its 0xAE, as the trap
/// sets them before the entity is added (FACT, exe 103-457 `FUN_14055cf30`), no rotation at turn 0
/// and 0x0C {f1} only for a team its prefab does not hold (OBSERVED, the module docs' table).
///
/// It goes as [`super::object_despawn`].
///
/// # Errors
///
/// As [`effects_delta`], for the effects it holds; [`BuildError`] for a stat index of
/// [`InheritedStats::Some`] not below the 47.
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
        // 0xAE f1 never written by the client, sent by the official
        // server in every icicle spawn (OBSERVED, 27 of 27).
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
