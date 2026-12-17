//! Entities and their components: the bodies trvd builds and the messages that carry them
//! (`WORLD_ENTITY_UPDATE`, `WORLD_PLAYER_FULL_DATA`, `WORLD_PLAYER_REMOVED`,
//! `WORLD_SPAWN_ENTITY`, `WORLD_ENTITY_POSITION`). The updates of the game actions and of mobs
//! and combat are among them; the `events` module's docs say what they answer. The puppets and
//! the tests read these messages with [`crate::reading`].
//!
//! Component bodies are built with libretrv-entity against the component schema
//! (protocol/components/p1-103-457.yaml): whole with `Body`, in part with `Delta`, framed for
//! `WORLD_ENTITY_UPDATE` field 1 with `UpdateBuilder`. Every body
//! here has a fixed shape whatever the builder's input, so a refusal of the schema is a bug here,
//! which the tests catch (`builders_reproduce_the_observed_bytes`).

use std::collections::BTreeMap;
use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawField, RawMessage, RawValue};
use libretrv_content::tables::DamageInfo;
use libretrv_entity::{Body, Delta, Obj, UpdateBuilder, Val, wires};
use libretrv_world::EntityId;
use libretrv_world::liquids::Liquid;
use libretrv_world::locks::Lock;
use libretrv_world::mobs::sheet::{CAST_SLOW_KEY, HEAL_KEY, MATCH_LABEL, WALK_SLOW_KEY};
use libretrv_world::tower::Portal;

/// Why a body here is never refused.
const IN_SCHEMA: &str = "the body's fields are in the component schema, of their types";

/// `body` framed as an update's component, `[uleb type][uleb body length][body]`.
fn framed(body: &Body) -> Vec<u8> {
    let mut run = UpdateBuilder::new();
    run.push(body);
    run.bytes()
}

/// `delta` framed as an update's component, `[uleb type][uleb body length][body]`.
fn framed_delta(delta: &Delta) -> Vec<u8> {
    let mut run = UpdateBuilder::new();
    run.push_delta(delta);
    run.bytes()
}

/// Component type of the quick-slot mode (`SetMode`, `SetQuickSlot`): field 1 is a `KQuickSlotMode`,
/// Adventure 0, Build 1, PVP 2, Discovery 3 (OBSERVED, s7-net-events section 10).
pub use libretrv_entity::wires::QUICK_SLOT as QUICK_SLOT_COMPONENT;

/// The answer to `SetMode`: `WORLD_ENTITY_UPDATE {0: player, 1: 5e 03 10 <zigzag mode> 1e}`, field 1
/// the mode the player switched to (OBSERVED in 12 of 12, s7-net-events section 10), to the others
/// too (UNKNOWN).
#[must_use]
pub fn build_mode_update(player: u64, mode: i64) -> RawMessage {
    let mut quick_slots = Body::new(wires::QUICK_SLOT).expect(IN_SCHEMA);
    quick_slots.set(1, Val::Int(mode)).expect(IN_SCHEMA);
    entity_update(player, &[framed(&quick_slots)])
}

/// The answer to `SetFixtureQuickSlotAndMode (slot)`: the quick-slot component 0x5E with the
/// fixture quick slot (f6) and the selected slot (f4) at `slot`, and the mode `mode` in f1 when it
/// changed (FACT `FUN_140789360`: both fields, then build mode).
#[must_use]
pub fn fixture_slot_update(player: u64, mode: Option<i64>, slot: i64) -> RawMessage {
    let mut quick_slots = Body::new(wires::QUICK_SLOT).expect(IN_SCHEMA);
    if let Some(mode) = mode {
        quick_slots.set(1, Val::Int(mode)).expect(IN_SCHEMA);
    }
    quick_slots.set(4, Val::Int(slot)).expect(IN_SCHEMA);
    quick_slots.set(6, Val::Int(slot)).expect(IN_SCHEMA);
    entity_update(player, &[framed(&quick_slots)])
}

/// Component type of an entity's transform in entity blobs and `WORLD_ENTITY_UPDATE`: field 0 the
/// position (`0c 34`, three f32), field 1 the velocity (`1c 34`), field 6 the rotation (`6c 44`,
/// a quaternion), the body ending `1e` (OBSERVED, s1-gameplay-messages sections 3.2 and 12.3).
pub use libretrv_entity::wires::TRANSFORM as TRANSFORM_COMPONENT;

/// Component type of a player's per-class data, whose field 2 is the active class, a zigzag
/// integer (OBSERVED: it equalled the class of every `SetClass` 0.1 to 0.16 s after it;
/// s1-gameplay-messages section 12.3).
pub use libretrv_entity::wires::CLASS as CLASS_COMPONENT;

/// The transform (0x2E) with field 0 the position and, when given, field 1 the velocity and field
/// 6 the facing, the quaternion of [`yaw_quaternion`]: the fields in that order, each a fixed array
/// of f32, as in the mobs' 49-byte form (OBSERVED, s8-mob-motion section 3.2).
pub(super) fn transform(position: [f32; 3], velocity: Option<[f32; 3]>, yaw: Option<f32>) -> Body {
    let mut transform = Body::new(wires::TRANSFORM).expect(IN_SCHEMA);
    transform
        .set(0, Val::Floats(position.to_vec()))
        .expect(IN_SCHEMA);
    if let Some(velocity) = velocity {
        transform
            .set(1, Val::Floats(velocity.to_vec()))
            .expect(IN_SCHEMA);
    }
    if let Some(yaw) = yaw {
        transform
            .set(6, Val::Floats(yaw_quaternion(yaw).to_vec()))
            .expect(IN_SCHEMA);
    }
    transform
}

/// A transform component, `[uleb 0x2E][uleb body length][body]`, with the position and, when
/// given, the velocity and the facing ([`yaw_quaternion`]): 32 bytes for a position alone (OBSERVED
/// sizes).
#[must_use]
pub fn transform_component(
    position: [f32; 3],
    velocity: Option<[f32; 3]>,
    yaw: Option<f32>,
) -> Vec<u8> {
    framed(&transform(position, velocity, yaw))
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: transform component}`: how a client sees another
/// player move (OBSERVED, s1-gameplay-messages section 3.2), its facing taken from `SetInput`.
#[must_use]
pub fn transform_update(
    entity: u64,
    position: [f32; 3],
    velocity: Option<[f32; 3]>,
    yaw: Option<f32>,
) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, transform_component(position, velocity, yaw)),
        ],
    }
}

/// `data` as a zlib stream the way the official server writes `WORLD_PLAYER_FULL_DATA` field 1:
/// deflated at level 1 (header `78 01`), ending in a sync flush (`00 00 ff ff`), never finished
/// (OBSERVED, docs/research/s2b-s7a-login-anatomy.md section 5 and s1-gameplay-messages section
/// 12.1; the redacted goldens hold `78 9c` there because redaction compressed the streams again
/// after masking the names). The entity the others get of a built player is some 2.5 to 4.2 KB
/// and deflates to a fraction of that.
#[must_use]
pub fn zlib_unfinished(data: &[u8]) -> Vec<u8> {
    use flate2::{Compress, Compression, FlushCompress};
    let mut deflater = Compress::new(Compression::fast(), true);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    loop {
        // Stored blocks grow data by 5 bytes in 65,535 at worst; the flush adds a few more.
        out.reserve(data.len() / 8 + 1024);
        let room = out.capacity() - out.len();
        let before = deflater.total_out();
        let rest = usize::try_from(deflater.total_in())
            .ok()
            .and_then(|taken| data.get(taken..))
            .unwrap_or_default();
        if deflater
            .compress_vec(rest, &mut out, FlushCompress::Sync)
            .is_err()
        {
            // miniz_oxide does not fail on a fresh stream with room to write; were it to, the
            // stream so far stays as it is, and an inflater reads it up to there.
            return out;
        }
        let made = usize::try_from(deflater.total_out() - before).unwrap_or(usize::MAX);
        // The flush is complete once every byte is taken and the output did not fill up.
        if u64::try_from(data.len()).ok() == Some(deflater.total_in()) && made < room {
            return out;
        }
    }
}

/// `WORLD_PLAYER_FULL_DATA {0: entity id, 1: zlib of blob}`: another player is present. The
/// entity the hub entry builds for the others ([`crate::HubEntry::others_entity`]; the content
/// INFERRED, docs/research/protocol-map/entities.md section 2), framed as
/// `WORLD_LOCAL_PLAYER_LOADED` field 2 (OBSERVED) and compressed by [`zlib_unfinished`]. Players
/// arrive this way, never as a `WORLD_SPAWN_ENTITY` (OBSERVED, s1-gameplay-messages section 5).
#[must_use]
pub fn player_full_data_of(entity: u64, blob: &[u8]) -> RawMessage {
    RawMessage {
        type_id: wire::WorldPlayerFullData::TYPE_ID,
        fields: vec![
            RawField::uint(0, entity),
            RawField::bytes(1, zlib_unfinished(blob)),
        ],
    }
}

/// `WORLD_PLAYER_REMOVED {0: entity id}` (0x0AA401B5): a player left. OBSERVED: it named a
/// player of an earlier `WORLD_PLAYER_FULL_DATA` in 104 of 104 cases (s1-gameplay-messages
/// section 5).
#[must_use]
pub fn player_removed(entity: u64) -> RawMessage {
    wire::WorldPlayerRemoved {
        entity_id: Some(entity),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The origin of the 16-block cell holding `position`, `floor(v / 16) * 16` on each axis: what
/// `WORLD_SPAWN_ENTITY` fields 3 to 5 and `WORLD_ENTITY_POSITION` fields 1 to 3 carry (OBSERVED 97
/// of 97).
#[must_use]
pub fn cell_origin(position: [f32; 3]) -> [i32; 3] {
    // `as` saturates (and takes NaN to 0); positions in a world are far inside the range.
    position.map(|value| ((f64::from(value) / 16.0).floor() * 16.0) as i32)
}

/// The cell coordinates as fields `first` to `first + 2`, each left out when 0, as the official
/// encoder does (OBSERVED, s7-spawn-and-chat section 3.1).
pub(super) fn cell_fields(first: u32, position: [f32; 3]) -> impl Iterator<Item = RawField> {
    cell_origin(position)
        .into_iter()
        .zip(first..)
        .filter(|(value, _)| *value != 0)
        .map(|(value, num)| RawField::int(num, i64::from(value)))
}

/// How long after a mob's birth its activation update goes out: S1's came 0.039 s after in the
/// median, always in the next frame (OBSERVED, docs/research/s7-spawn-and-chat.md section 4.1).
pub const ACTIVATION_DELAY: Duration = Duration::from_millis(40);

/// `WORLD_SPAWN_ENTITY {0: entity id, 1: override list, 2: asset path, 3/4/5: cell origin}`: a mob
/// comes into being from the client's own prefab `prefabs/<asset path>.binfab` with `overrides`
/// applied (OBSERVED, docs/research/s7-spawn-and-chat.md sections 2.1, 3.1 and 5.2).
#[must_use]
pub fn object_spawn(
    entity: u64,
    asset_path: &str,
    overrides: Vec<u8>,
    position: [f32; 3],
) -> RawMessage {
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(entity)),
        RawField::bytes(1, overrides),
        RawField::text(2, asset_path),
    ];
    fields.extend(cell_fields(3, position));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// `WORLD_SPAWN_ENTITY {0: entity, 1: components, 2: prefab, 3/4/5: cell, 6: owner, 7: key}`, the
/// asset-path form (gap-1-2 §2): `components` a bare component list over the prefab `path`'s, the
/// cell of `at` (zeros left out), and f6 the shooter and f7 its prediction key when `shooter` is
/// given (a spawn with 0x28 alone, gap-1-2 §4). [`object_spawn`] without the shooter.
#[must_use]
pub fn asset_spawn(
    entity: u64,
    path: &str,
    components: Vec<u8>,
    at: [f32; 3],
    shooter: Option<(u64, i64)>,
) -> RawMessage {
    let mut spawn = object_spawn(entity, path, components, at);
    if let Some((owner, key)) = shooter {
        spawn.fields.push(RawField::new(6, RawValue::Varint(owner)));
        spawn.fields.push(RawField::int(7, key));
    }
    spawn
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <0x178 {2: scale}>}`: a player's head drawn at `scale`, its
/// attachments' head scale (FACT that a 0x156 with s1 f6 scales a float of 0x178,
/// `FUN_140736f10`; INFERRED that it is f2, the field the skins set and the face code copies,
/// `FUN_1401cd270`).
#[must_use]
pub fn head_scale_update(entity: u64, scale: f32) -> RawMessage {
    let mut run = UpdateBuilder::new();
    let mut parts = Delta::new(super::abilities::PARTS_COMPONENT).expect(IN_SCHEMA);
    parts.set(2, Val::F32(scale)).expect(IN_SCHEMA);
    run.push_delta(&parts);
    entity_update(entity, &[run.bytes()])
}

/// The bounds component: f0 the box's size (FACT `FUN_140569a10`).
const BOUNDS_COMPONENT: u64 = 0x2a;

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <0x2E {4: scale}, 0x0A {4: {1: radius, 2: height}}, 0x2A
/// {0: bounds}>}`: what a scale by health changed of the entity's drawn size, each part it has
/// (OBSERVED: every plant's growth, 56 of 56, in the chloromancer golden; the
/// capsule's f1 and f2 alone).
#[must_use]
pub fn scale_update(
    entity: u64,
    scale: f32,
    capsule: Option<[f32; 2]>,
    bounds: Option<[f32; 3]>,
) -> RawMessage {
    let size = Size {
        scale: Some(scale),
        radius: capsule.map(|[radius, _]| radius),
        height: capsule.map(|[_, height]| height),
        bounds,
    };
    size_update(entity, &size)
}

/// The parts of an entity's drawn size one update tells, each `None` that it leaves out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Size {
    /// 0x2E f4.
    pub scale: Option<f32>,
    /// 0x0A f4's f1, its capsule's radius.
    pub radius: Option<f32>,
    /// 0x0A f4's f2, its capsule's height.
    pub height: Option<f32>,
    /// 0x2A f0.
    pub bounds: Option<[f32; 3]>,
}

/// [`scale_update`] of the parts `size` holds alone, in its order, a capsule of one part its f4
/// with that field alone (OBSERVED gap-2-10 §2.3: a berserker's add frame 0x0A {4: {2: h + 1}},
/// a later stack's 0x2A alone).
#[must_use]
pub fn size_update(entity: u64, size: &Size) -> RawMessage {
    let mut run = UpdateBuilder::new();
    if let Some(scale) = size.scale {
        let mut transform = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
        transform.set(4, Val::F32(scale)).expect(IN_SCHEMA);
        run.push_delta(&transform);
    }
    if size.radius.is_some() || size.height.is_some() {
        let mut shape = Obj::new();
        if let Some(radius) = size.radius {
            shape = shape.with(1, Val::F32(radius));
        }
        if let Some(height) = size.height {
            shape = shape.with(2, Val::F32(height));
        }
        let mut body = Delta::new(wires::RIGID_BODY).expect(IN_SCHEMA);
        body.set(4, Val::Obj(shape)).expect(IN_SCHEMA);
        run.push_delta(&body);
    }
    if let Some(bounds) = size.bounds {
        let mut box_size = Delta::new(BOUNDS_COMPONENT).expect(IN_SCHEMA);
        box_size
            .set(0, Val::Floats(bounds.to_vec()))
            .expect(IN_SCHEMA);
        run.push_delta(&box_size);
    }
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: activation}`: what followed 77 of S1's 97 mob births
/// about 40 ms later ([`ACTIVATION_DELAY`]), the components 0x58, 0x26, 0x0E and 0x76 that make the
/// mob active (OBSERVED, s7-spawn-and-chat section 4.1).
#[must_use]
pub fn object_activation(entity: u64, activation: Vec<u8>) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, activation),
        ],
    }
}

/// `WORLD_ENTITY_POSITION {0: entity id, 1/2/3: cell origin}`: a mob of [`object_spawn`] at
/// `position` goes away (OBSERVED: the last message about a mob, s7-spawn-and-chat.md section 4.3;
/// INFERRED: its ability entities go with it).
#[must_use]
pub fn object_despawn(entity: u64, position: [f32; 3]) -> RawMessage {
    let mut fields = vec![RawField::new(0, RawValue::Varint(entity))];
    fields.extend(cell_fields(1, position));
    RawMessage {
        type_id: wire::WorldEntityPosition::TYPE_ID,
        fields,
    }
}

/// The tag of an ally (STUB, the PS4 stub's ally spawn; FACT that the client tests entities for
/// it, docs/research/protocol-map/components.md 0xD4).
pub const ALLY_TAG: &str = "playerally";

/// The stats of 0x0E f0 (FACT, 47).
const STAT_COUNT: u64 = 47;

/// `WORLD_SPAWN_ENTITY {0: ally, 1: overrides, 2: npc prefab, 3/4/5: cell}`: a player's ally of the
/// NPC prefab `npc` at `position` facing `yaw` (OBSERVED, docs/research/gear-items.md section 6.3):
/// its transform, its team (OBSERVED in 205 of 263), its tags (STUB), a mob's stats and its health
/// (OBSERVED, s7-spawn-and-chat section 3.2), without which it is not alive to the client or cannot
/// walk (FACT, alive-and-stats.md section 4; FACT, gear-items.md section 6.3).
#[must_use]
pub fn ally_spawn(
    ally: u64,
    owner: u64,
    npc: &str,
    position: [f32; 3],
    yaw: f32,
    birth_stats: &BTreeMap<u64, f32>,
    health: f32,
) -> RawMessage {
    let mut moved = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
    moved
        .set(0, Val::Floats(position.to_vec()))
        .and_then(|t| t.set(6, Val::Floats(yaw_quaternion(yaw).to_vec())))
        .expect(IN_SCHEMA);
    let mut team = Delta::new(wires::TEAM).expect(IN_SCHEMA);
    team.set(0, Val::I64(i64::try_from(owner).unwrap_or(i64::MAX)))
        .expect(IN_SCHEMA);
    let mut tags = Delta::new(wires::TAGS).expect(IN_SCHEMA);
    tags.set(1, Val::List(vec![Val::Str(ALLY_TAG.to_owned())]))
        .expect(IN_SCHEMA);
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    let mut sheet = birth_stats.clone();
    sheet.insert(2, health);
    for (index, value) in sheet {
        stats
            .set_index(0, STAT_COUNT, index, Val::F32(value))
            .expect(IN_SCHEMA);
    }
    let mut current = Body::new(wires::HEALTH).expect(IN_SCHEMA);
    current
        .set(22, Val::F64(f64::from(health)))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&moved)
        .push_delta(&team)
        .push_delta(&tags)
        .push_delta(&stats)
        .push(&current);
    object_spawn(ally, npc, run.bytes(), position)
}

/// `WORLD_ENTITY_UPDATE {0: ally, 1: 0x58 standing, 0x26 {1: 0}, 0x0E the walking slow}`: the
/// ally's activation, in its spawn's frame (OBSERVED, docs/research/gear-items.md section 6.3): a
/// mob's (`MobCatalog::activation`) without 0x76, which an ally NPC prefab does not hold (FACT),
/// and without 0x9E (FACT, `FUN_14075a930`).
#[must_use]
pub fn ally_activation(ally: u64, slow: f32) -> RawMessage {
    let mut ground = Body::new(wires::GROUND).expect(IN_SCHEMA);
    ground.set(1, Val::Int(0)).expect(IN_SCHEMA);
    entity_update(
        ally,
        &[
            mob_motion_component(8),
            framed(&ground),
            framed_delta(&walk_slow(Some(slow))),
        ],
    )
}

/// The key of an ally's `MatchOwnerSpeed` in its stats map (0x0E f1), the walking slow's being
/// [`WALK_SLOW_KEY`] (OBSERVED).
const MATCH_KEY: u64 = 1;

/// `WORLD_ENTITY_UPDATE {0: ally, 1: <0x0E>}`: what changes of the ally's MovementSpeed modifiers
/// from the pace `was` to `pace`, `None` when nothing does: the walking slow, key 0, and
/// `MatchOwnerSpeed`, key 1, only what changed (OBSERVED, docs/research/gear-items.md section 6.3);
/// the client moves the ally no faster than they allow (FACT, the same section).
#[must_use]
pub fn ally_pace(
    ally: u64,
    was: libretrv_world::allies::Pace,
    pace: libretrv_world::allies::Pace,
    walk_slow: f32,
) -> Option<RawMessage> {
    use libretrv_world::allies::Pace;
    use libretrv_world::stats::op;
    let slow = |pace| (pace != Pace::Stand).then_some(walk_slow);
    let matched = |pace| match pace {
        Pace::Match(speed) => Some(speed),
        _ => None,
    };
    if slow(was) == slow(pace) && matched(was) == matched(pace) {
        return None;
    }
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    if slow(was) != slow(pace) {
        let modifier = speed_modifier(op::MULTIPLY, slow(pace), "npcmovement", -1);
        stats
            .insert_entry(1, WALK_SLOW_KEY, Val::Obj(modifier))
            .expect(IN_SCHEMA);
    }
    match (matched(was), matched(pace)) {
        (_, Some(speed)) => {
            // The id's eight bytes as they are.
            let source = ally as i64;
            let modifier = speed_modifier(op::SET, Some(speed * 10.0), MATCH_LABEL, source);
            stats
                .insert_entry(1, MATCH_KEY, Val::Obj(modifier))
                .expect(IN_SCHEMA);
        }
        (Some(_), None) => {
            stats.remove_entry(1, MATCH_KEY).expect(IN_SCHEMA);
        }
        (None, None) => {}
    }
    let size = if matched(pace).is_some() { 2 } else { 1 };
    stats.map_count(1, size).expect(IN_SCHEMA);
    Some(entity_update(ally, &[framed_delta(&stats)]))
}

pub use libretrv_world::MOB_TEAM;

/// A bullet as its spawn carries it, a mob's or a player's ([`bullet_spawn_of`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BulletSpawn<'a> {
    /// The bullet's id, field 0.
    pub bullet: u64,
    /// Who shot it: field 6 and 0x0C f0.
    pub owner: u64,
    /// The shooter's team, 0x0C f1: [`MOB_TEAM`] for a mob's, 1 for a player's (OBSERVED: 112 of
    /// 112 `iceshards_bullet` spawns).
    pub team: i64,
    /// Field 7: the id the owner's client gave its own prediction of the bullet, for a player's
    /// the next draw of the generator both sides keep (FACT `FUN_140767240`, `FUN_1404ebb50`;
    /// docs/research/abilities-icemage.md section 3.7); for a mob's a number of its own.
    pub draw: u64,
    /// The bullet's prefab path, field 2.
    pub path: &'a str,
    /// Where it leaves from, 0x2E f0 (and the spawn's cell).
    pub origin: [f32; 3],
    /// Its velocity, 0x2E f1.
    pub velocity: [f32; 3],
    /// Its gravity, 0x2E f3, when it sets one over its prefab's: a throw's 0x72 f2 (OBSERVED, a
    /// bomb's −46; docs/research/strikes.md section 6).
    pub gravity: Option<f32>,
    /// Its facing, 0x2E f6 as [`yaw_quaternion`]'s rotation (OBSERVED: every bullet's rotation
    /// turned about y alone, 111 of 111 for the ice mage's on its main connection).
    pub yaw: f32,
    /// Its nose's pitch after the yaw, for one that keeps its nose along its flight: 0x2E f6 is
    /// then [`flight_quaternion`]'s and 0xAE f14 true, so that its client turns it so at each step
    /// (FACT `FUN_140786630`); a conveyance form's throw's (crate::world::host::forms).
    pub pitch: Option<f32>,
    /// The world clock's seconds at the spawn, 0xAE f1.
    pub world_time: f64,
    /// Its lifetime, 0xAE f2.
    pub lifetime: Duration,
    /// Its collision mask, 0xAE f6, when it sets one over the schema's default: a throw's 0x72 f24
    /// (OBSERVED 27 of 27).
    pub mask: Option<i64>,
    /// A 0x22A's own, which its spawn holds in place of 0xAE; `None` for a 0xAE.
    pub returner: Option<libretrv_world::ability_entities::ReturnerSpawn>,
    /// Whether fields 6 and 7 are left out: a spawn its owner's client builds as anyone's rather
    /// than matching a prediction (FACT `FUN_1404ebb50`), for a conveyance form's throw, which it
    /// did not predict (crate::world::host::forms).
    pub unclaimed: bool,
}

/// `WORLD_SPAWN_ENTITY {0: bullet, 1: overrides, 2: prefab, 3/4/5: cell, 6: owner, 7: draw}`: the
/// bullet `spawn` of its prefab, leaving its origin at its velocity (OBSERVED,
/// docs/research/s8-mob-attacks.md section 8.2 and abilities-icemage.md section 4.1), with 0x2E,
/// 0xAE, 0x0C and 0x28 over it. Without a prediction of field 6's owner its client drops the spawn
/// (FACT, `FUN_1404ebb50`); field 7 goes by the value rule (OBSERVED: 54 of 112 draws wire 2).
#[must_use]
pub fn bullet_spawn_of(spawn: &BulletSpawn<'_>) -> RawMessage {
    let mut transform = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
    transform
        .set(0, Val::Floats(spawn.origin.to_vec()))
        .and_then(|t| t.set(1, Val::Floats(spawn.velocity.to_vec())))
        .expect(IN_SCHEMA);
    if let Some(gravity) = spawn.gravity {
        transform.set(3, Val::F32(gravity)).expect(IN_SCHEMA);
    }
    let rotation = match spawn.pitch {
        Some(pitch) => flight_quaternion(spawn.yaw, pitch),
        None => yaw_quaternion(spawn.yaw),
    };
    transform
        .set(6, Val::Floats(rotation.to_vec()))
        .expect(IN_SCHEMA);
    let wire = spawn
        .returner
        .map_or(wires::PROJECTILE, |_| wires::RETURNER);
    let mut projectile = Delta::new(wire).expect(IN_SCHEMA);
    // The client never writes 0xAE f1 (flag 0x1); the official server
    // sent the world time there in every bullet spawn (OBSERVED, libretrv_entity's OBSERVED list).
    projectile
        .set_observed(0, 1, Val::F32(spawn.world_time as f32))
        .and_then(|p| p.set_in(0, 2, Val::F32(spawn.lifetime.as_secs_f32())))
        .expect(IN_SCHEMA);
    if let Some(mask) = spawn.mask {
        projectile.set_in(0, 6, Val::Int(mask)).expect(IN_SCHEMA);
    }
    if spawn.pitch.is_some() {
        projectile.set_in(0, 14, Val::Bool(true)).expect(IN_SCHEMA);
    }
    if let Some(returner) = spawn.returner {
        // OBSERVED: f7 on a piercing one alone (12 of 12), none on the others (63 of 63).
        if returner.pierce != 0 {
            projectile
                .set_in(0, 7, Val::Int(returner.pierce))
                .expect(IN_SCHEMA);
        }
        projectile
            .set_in(0, 11, Val::Int(returner.turns_on))
            .and_then(|p| p.set_in(1, 2, Val::Floats(returner.start.to_vec())))
            .expect(IN_SCHEMA);
    }
    let mut team = Delta::new(wires::TEAM).expect(IN_SCHEMA);
    // The id's eight bytes as they are.
    team.set(0, Val::I64(spawn.owner as i64))
        .and_then(|t| t.set(1, Val::I64(spawn.team)))
        .expect(IN_SCHEMA);
    let mut predicted = Delta::new(wires::PREDICTED).expect(IN_SCHEMA);
    predicted.set(0, Val::Bool(true)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&transform)
        .push_delta(&projectile)
        .push_delta(&team)
        .push_delta(&predicted);
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(spawn.bullet)),
        RawField::bytes(1, run.bytes()),
        RawField::text(2, spawn.path),
    ];
    fields.extend(cell_fields(3, spawn.origin));
    if !spawn.unclaimed {
        fields.push(RawField::new(6, RawValue::Varint(spawn.owner)));
        fields.push(RawField::int(7, spawn.draw as i64));
    }
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// `WORLD_SPAWN_ENTITY {0: entity, 1: overrides, 2: prefab, 3/4/5: cell, 6: owner, 7: draw}` of a
/// predicted entity that does not fly, as [`bullet_spawn_of`]'s with 0x2E, 0x0C and 0x28 (OBSERVED
/// 1).
#[must_use]
pub fn predicted_spawn_of(
    entity: u64,
    owner: u64,
    team: i64,
    draw: u64,
    path: &str,
    origin: [f32; 3],
) -> RawMessage {
    let mut transform = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
    transform
        .set(0, Val::Floats(origin.to_vec()))
        .expect(IN_SCHEMA);
    let mut ids = Delta::new(wires::TEAM).expect(IN_SCHEMA);
    // The id's eight bytes as they are.
    ids.set(0, Val::I64(owner as i64))
        .and_then(|t| t.set(1, Val::I64(team)))
        .expect(IN_SCHEMA);
    let mut predicted = Delta::new(wires::PREDICTED).expect(IN_SCHEMA);
    predicted.set(0, Val::Bool(true)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&transform)
        .push_delta(&ids)
        .push_delta(&predicted);
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(entity)),
        RawField::bytes(1, run.bytes()),
        RawField::text(2, path),
    ];
    fields.extend(cell_fields(3, origin));
    fields.push(RawField::new(6, RawValue::Varint(owner)));
    fields.push(RawField::int(7, draw as i64));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// A 0x22A's update at its turn: f7 `pierce`, f4 empty, and f3 with what `to` changes of `from`
/// (OBSERVED 75 of 75, the new capture N: f7 −2 and an empty f4 on all, f3 {f32} on the bow's alone,
/// whose hits differ there; no velocity, as the client flies the turn itself, FACT `FUN_1406319e0`).
#[must_use]
pub fn bullet_turned(bullet: u64, pierce: i64, from: &DamageInfo, to: &DamageInfo) -> RawMessage {
    let mut projectile = Delta::new(wires::RETURNER).expect(IN_SCHEMA);
    let changed = changed_hit(from, to);
    if changed != Obj::new() {
        projectile.set(3, Val::Obj(changed)).expect(IN_SCHEMA);
    }
    projectile
        .set(4, Val::Str(String::new()))
        .and_then(|p| p.set(7, Val::Int(pierce)))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&projectile);
    entity_update(bullet, &[run.bytes()])
}

/// The `DamageParameters` fields of `to` that differ from `from`, among those a 0x22A's two hits
/// could differ in by what they deal (FACT, the install: f32 alone).
fn changed_hit(from: &DamageInfo, to: &DamageInfo) -> Obj {
    let mut changed = Obj::new();
    if from.block_damage != to.block_damage {
        changed.put(0, 31, Val::I64(to.block_damage));
    }
    if from.flat != to.flat {
        changed.put(0, 32, Val::I64(to.flat));
    }
    if from.factor.to_bits() != to.factor.to_bits() {
        changed.put(0, 12, Val::F32(to.factor));
    }
    changed
}

/// Where a placed object on the block cell `cell` stands: the centre of the cell's floor, as the
/// official server put a crafting station placed on a cell (OBSERVED once in S1, 0.209 s after its
/// `SetPlacement`: the cell plus (0.5, 0, 0.5); docs/research/s9-map-columns.md section 14).
#[must_use]
pub fn placed_object_position(cell: [i32; 3]) -> [f32; 3] {
    // Cells lie in the world's bounds, far inside the range an f32 holds exactly.
    let [x, y, z] = cell.map(f64::from);
    [(x + 0.5) as f32, y as f32, (z + 0.5) as f32]
}

/// The yaw of a placed object turned `rotation` quarter turns: a quarter turn is −90° about the
/// vertical axis, written as 270° (INFERRED from one OBSERVED pair, docs/research/s9-map-columns.md
/// section 14).
#[must_use]
pub fn placed_object_yaw(rotation: u8) -> f32 {
    let quarters = f32::from(rotation % 4);
    (-quarters * std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU)
}

/// `WORLD_SPAWN_ENTITY {0: entity id, 1: transform, 2: path, 3/4/5: cell origin}`: a placed object
/// spawned from the client's own prefab with a transform alone (OBSERVED: 271 of S1's 273
/// placeables), read over it as a bare component list (FACT, docs/research/protocol-map/entities.md
/// section 8), on `cell` turned `rotation` quarter turns ([`placed_object_yaw`]).
#[must_use]
pub fn placed_object_spawn(entity: u64, path: &str, cell: [i32; 3], rotation: u8) -> RawMessage {
    placed_object_spawn_with(entity, path, cell, rotation, &[])
}

/// [`placed_object_spawn`] with the overrides `more` (an [`UpdateBuilder`]'s bytes) after its
/// transform.
#[must_use]
pub fn placed_object_spawn_with(
    entity: u64,
    path: &str,
    cell: [i32; 3],
    rotation: u8,
    more: &[u8],
) -> RawMessage {
    let position = placed_object_position(cell);
    let yaw = (!rotation.is_multiple_of(4)).then(|| placed_object_yaw(rotation));
    let overrides = [&transform_component(position, None, yaw)[..], more].concat();
    object_spawn(entity, path, overrides, position)
}

/// The placed object component, 0x134, whose f15, f16 and f17 an open tower portal's text reads
/// (FACT, `FUN_14038da70`; docs/research/protocol-map/components.md).
pub const PLACED_OBJECT_COMPONENT: u64 = 0x134;

/// A station's open portal's spawn ([`placed_object_spawn`]) with 0x134 over its prefab's, as the
/// exe's fill writes it (FACT, `FUN_140563a80`): the floor set, difficulty, levels and opener's
/// name, which the client reads into its prompt (FACT; the order INFERRED).
///
/// # Errors
///
/// [`libretrv_entity::BuildError`] when the body does not fit the client's class, a bug here.
pub fn open_portal_spawn(
    entity: u64,
    path: &str,
    cell: [i32; 3],
    rotation: u8,
    portal: &Portal,
) -> Result<RawMessage, libretrv_entity::BuildError> {
    let floor_set = i64::try_from(portal.floor).map_or(-1, |floor| floor - 1);
    let mut placed = Body::new(PLACED_OBJECT_COMPONENT)?;
    placed.set(15, Val::Int(floor_set))?.set(16, Val::Int(0))?;
    placed.set(17, Val::Int(portal.difficulty as i64))?;
    let [level, loot] = portal.levels;
    placed.set(1, Val::Int(level))?.set(21, Val::Int(loot))?;
    placed.set(25, Val::Str(portal.opener.clone()))?;
    let mut run = UpdateBuilder::new();
    run.push(&placed);
    Ok(placed_object_spawn_with(
        entity,
        path,
        cell,
        rotation,
        &run.bytes(),
    ))
}

/// The conveyance component: field 1 the conveyance's collectable slot, field 2 its kind, both
/// zigzag scalars (OBSERVED, s7-net-events section 8; `SetClientMounted` field 4 is its id, 81).
pub use libretrv_entity::wires::CONVEYANCE as CONVEYANCE_COMPONENT;

/// The equipment component, whose field 2 is a vector of 53 integers, element 0 the mask of the
/// reasons the held equipment is hidden (OBSERVED, s7-net-events section 8;
/// `HideEquipmentSlot` field 4 is its id, 66).
pub use libretrv_entity::wires::EQUIPMENT as EQUIPMENT_COMPONENT;

/// Conveyance kind of a player on foot: -1 (`20 01`, OBSERVED).
pub const ON_FOOT: i64 = -1;

/// Conveyance kind while gliding on wings: 2 (`20 04`, OBSERVED); the exe's conveyance enum is
/// `Mount` 0, `Cart` 1, `Wings` 2, `Boat` 3 (s7-action-content section 2.5).
pub const WINGS_KIND: i64 = 2;

/// Conveyance kind of a sailed boat: 3, the enum's `Boat` (OBSERVED: 5 of 5 boat mounts).
pub const BOAT_KIND: i64 = 3;

/// The wings' collectable slot, 13 (OBSERVED: `SetClientMounted (2, 13)`; `Wings` in the
/// equipment-slot enum).
pub const WINGS_SLOT: i64 = 13;

/// The `HideEquipmentSlot` reason a conveyance gives: 1 (OBSERVED in 51 of 51 with a conveyance;
/// build mode gives 8).
pub const CONVEYANCE_HIDE_REASON: i64 = 1;

/// The conveyance kind a collectable slot of `SetClientMounted` stands for: slot 12 (`Mount`) is
/// kind 0, slot 22 (`Cart`, the magrider) kind 1, slot 13 (`Wings`) kind 2 (OBSERVED pairs,
/// s7-net-events section 8), slot 14 (`Boat`) kind 3 (FACT: the enum's `Boat`, and `EquipBoat`
/// binds slot 14; no golden shows a boat). `None` for another slot (the sail's among them).
#[must_use]
pub fn conveyance_kind(slot: i64) -> Option<i64> {
    match slot {
        12 => Some(0),
        22 => Some(1),
        WINGS_SLOT => Some(WINGS_KIND),
        14 => Some(BOAT_KIND),
        _ => None,
    }
}

/// The length of the equipment component's field 2, one flag word per equipment slot: 53
/// (OBSERVED, the count of every hide-mask delta; s7-net-events section 8).
const EQUIPMENT_SLOTS: u64 = 53;

/// A delta of the conveyance component: `a2 01 <len> [10 <zigzag slot>] 20 <zigzag kind> 1e`.
/// The official server put the slot in the updates other players got when the kind changed to a
/// conveyance, never in the rider's own (OBSERVED, s7-net-events section 8).
#[must_use]
pub fn conveyance_component(kind: i64, slot: Option<i64>) -> Vec<u8> {
    framed(&conveyance(kind, slot))
}

/// [`conveyance_component`]'s body, unframed, for an update that frames it with other changes.
#[must_use]
pub fn conveyance_body(kind: i64, slot: Option<i64>) -> Vec<u8> {
    conveyance(kind, slot).encode()
}

fn conveyance(kind: i64, slot: Option<i64>) -> Body {
    let mut mount = Body::new(wires::CONVEYANCE).expect(IN_SCHEMA);
    if let Some(slot) = slot {
        mount.set(1, Val::Int(slot)).expect(IN_SCHEMA);
    }
    mount.set(2, Val::Int(kind)).expect(IN_SCHEMA);
    mount
}

/// What a player rides as another client's copy of it holds it in the conveyance component:
/// f0 whether its client says it is mounted, f1 the slot, f2 the kind.
///
/// A copy's f0 is set only by the entity that spawns it: f0's flags (0x10c) hold 0x8, which the
/// reader of another entity's update skips (FACT `FUN_1404ec3a0`, mode 10), and the copy toggles
/// f0 itself at each relayed begin of the mount (the mount's use sets the state to the opposite of
/// f0, FACT `FUN_140773730`). So a copy spawned on foot while its player rides shows the opposite
/// of every later toggle. The official others' entity carried f0 to f3 for every player (OBSERVED,
/// S1's 90 others, f0 with two values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MountState {
    /// f0.
    pub mounted: bool,
    /// f1, the client's default 12 when none.
    pub slot: Option<i64>,
    /// f2, -1 on foot.
    pub kind: i64,
}

impl MountState {
    /// On foot, never mounted.
    pub const ON_FOOT: Self = Self {
        mounted: false,
        slot: None,
        kind: ON_FOOT,
    };

    /// The conveyance component of another player's entity holding this state.
    #[must_use]
    pub fn body(&self) -> Body {
        let mut mount = conveyance(self.kind, self.slot);
        mount.set(0, Val::Bool(self.mounted)).expect(IN_SCHEMA);
        mount
    }
}

/// How many conveyance kinds the conveyance component's field 6 holds a block for: 4 (FACT: the
/// client reads `f6[kind]` below 4, `FUN_140771e20`, and the no-ride sets all four,
/// `FUN_1407710e0`).
const CONVEYANCE_KINDS: u64 = 4;

/// The reason a held no-ride (0x300) sets in each of field 6's elements: 2 (FACT `FUN_14066f9b0`).
pub const NO_RIDE_REASON: i64 = 2;

/// `WORLD_ENTITY_UPDATE {0: player, 1: <0xA2>}` setting each of field 6's four elements, one per
/// conveyance kind, to [`NO_RIDE_REASON`] for the kinds of `barred` (a bit each: all four while a
/// no-ride holds, those a PvP match's map bars, ours) and 0 for the others, to the player's own
/// client, which dismounts while its kind's is set (FACT `FUN_140771e20`): an element delta, the
/// form the equipment's field 2 takes (OBSERVED, s7-net-events section 8), its four elements
/// alone; the official form is unseen (OBSERVED 0 of 667 0xA2 bodies).
#[must_use]
pub fn no_ride_update(player: u64, barred: u8) -> RawMessage {
    let mut mount = Delta::new(wires::CONVEYANCE).expect(IN_SCHEMA);
    for kind in 0..CONVEYANCE_KINDS {
        let reason = if barred & (1 << kind) != 0 {
            NO_RIDE_REASON
        } else {
            0
        };
        let set = mount.set_index(6, CONVEYANCE_KINDS, kind, Val::Int(reason));
        set.expect(IN_SCHEMA);
    }
    entity_update(player, &[framed_delta(&mount)])
}

/// The fishing state component 0x202 (index 257): field 0 `KFishingState`, flag 0xA1, which the
/// owner's client skips in updates of its own player (FACT, encoding.md mode 5).
pub const FISHING_STATE_COMPONENT: u64 = 0x202;

/// The rig, 0x50 (`crate::world::content::look::RIG`).
const RIG_COMPONENT: u64 = 0x50;

/// `WORLD_ENTITY_UPDATE {0: player, 1: <0x50 rig> <0x84 hide> <0x202 {0: state}>}` to the
/// others: the fisher's state, which their copies follow (FACT `FUN_1406d4880`; OBSERVED 1, 2, 3
/// and 0 on an observer), at a cast's begin and its reset with
/// what the authority changes of its look there (FACT `FUN_1406d36c0`, `FUN_1406d3b20`; OBSERVED
/// in this order): `rig`, the rig's delta of the pole at `AP_pole` and the weapon's parts off, or
/// back, and `hide`, the weapon's hide element (4 set while it fishes). The cast's 0x24
/// `{0: 16}` is not sent (ours).
#[must_use]
pub fn fishing_state_update(
    player: u64,
    state: i64,
    rig: Option<Vec<u8>>,
    hide: Option<i64>,
) -> RawMessage {
    let mut components = Vec::new();
    if let Some(rig) = rig {
        let mut run = UpdateBuilder::new();
        run.push_raw(RIG_COMPONENT, rig);
        components.push(run.bytes());
    }
    components.extend(hide.map(hide_mask_component));
    let mut fishing = Delta::new(FISHING_STATE_COMPONENT).expect(IN_SCHEMA);
    // Flag 0x1: the client never writes it, the official server sends it (OBSERVED).
    let set = fishing.set_observed(0, 0, Val::Int(state));
    set.expect(IN_SCHEMA);
    components.push(framed_delta(&fishing));
    entity_update(player, &components)
}

/// A delta of the equipment component setting the hide mask, the OR of the active
/// `HideEquipmentSlot` reasons, element 0 of field 2: `84 01 <len> be 02 d0 06 04 <zigzag mask> 08
/// 1e` (OBSERVED form: 1 with a conveyance, `04 02`; 8 in build mode, `04 10`; both, `04 12`).
#[must_use]
pub fn hide_mask_component(mask: i64) -> Vec<u8> {
    slot_hide_component(0, mask)
}

/// A delta of the equipment component setting the hide flags of equipment slot `slot`, its
/// element of field 2 (the weapon's is [`hide_mask_component`]'s; the client hides the banner's,
/// 33, and the hat's and face's too, FACT `FUN_1407c1db0`). Callers keep to the 53 slots; one past
/// them takes the last's rather than fail.
#[must_use]
fn slot_hide_component(slot: u64, mask: i64) -> Vec<u8> {
    let mut equipment = Delta::new(wires::EQUIPMENT).expect(IN_SCHEMA);
    equipment
        .set_index(
            2,
            EQUIPMENT_SLOTS,
            slot.min(EQUIPMENT_SLOTS - 1),
            Val::Int(mask),
        )
        .expect(IN_SCHEMA);
    framed_delta(&equipment)
}

/// The answer to `HideEquipmentSlot` for a slot other than the weapon's:
/// `WORLD_ENTITY_UPDATE {0: player, 1: <0x84 with the slot's flags>}`.
#[must_use]
pub fn slot_hide_update(player: u64, slot: u64, mask: i64) -> RawMessage {
    entity_update(player, &[slot_hide_component(slot, mask)])
}

/// The collision mask of a player's rigid body, 0x0A f11: the groups it collides with, the
/// client's default (FACT, `FUN_1408c77a0`).
pub const COLLISION_MASK: i64 = 0xD1;

/// The collision mask of a dead player (OBSERVED PC 1/1, the club world; the PS4 stub's too).
pub const DEAD_COLLISION_MASK: i64 = 0x30;

/// The collision mask a respawn puts back (OBSERVED PC 3 of 3, the club world and the minigame; not
/// the client's default, [`COLLISION_MASK`]).
pub const RESPAWN_COLLISION_MASK: i64 = 0xF0;

/// The hide-mask bit of a dead player, element 0 of 0x84 f2 (OBSERVED PC 1/1).
pub const DEAD_HIDE_MASK: i64 = 16;

/// The respawn gate 0x36 with `values` set (f0 a double whose use is UNKNOWN, f1 whether a respawn
/// is allowed, f2 the world time it is allowed after; FACT, `FUN_1407413d0`, `FUN_140741390`).
fn respawn_gate(values: &[(u64, Val)]) -> Vec<u8> {
    let mut gate = Body::new(wires::RESPAWN_GATE).expect(IN_SCHEMA);
    for (num, value) in values {
        gate.set(*num, value.clone()).expect(IN_SCHEMA);
    }
    framed(&gate)
}

/// The rigid body 0x0A with its collision mask `mask`.
fn collision_mask(mask: i64) -> Vec<u8> {
    let mut body = Body::new(wires::RIGID_BODY).expect(IN_SCHEMA);
    body.set(11, Val::Int(mask)).expect(IN_SCHEMA);
    framed(&body)
}

/// `WORLD_ENTITY_UPDATE` of a player's death, after its `OnPlayerDeath` and its tombstone: to its
/// own client 0x36 {f0: -1.0}, the hide mask [`DEAD_HIDE_MASK`], 0x02 {f11: -10.0} and the
/// collision mask [`DEAD_COLLISION_MASK`]; to the others the hide mask and the collision mask, the
/// shared fields of these (0x02 f11 is the owner's alone, 0x36 f0's use is UNKNOWN). OBSERVED PC
/// 1/1 (the club world), the same bytes as the PS4 stub's; the PC server sent the collision mask 38
/// ms later in an update of its own (here in the same, as the minigame's 2 of 2), and its 0x50,
/// 0x102 and 0x0E parts, the aura and the abilities its death ended, are left out (ours).
#[must_use]
pub fn death_update(player: u64, own: bool) -> RawMessage {
    let mut components = Vec::new();
    if own {
        components.push(respawn_gate(&[(0, Val::F64(-1.0))]));
    }
    components.push(hide_mask_component(DEAD_HIDE_MASK));
    if own {
        let mut health = Body::new(wires::HEALTH).expect(IN_SCHEMA);
        health.set(11, Val::F64(-10.0)).expect(IN_SCHEMA);
        components.push(framed(&health));
    }
    components.push(collision_mask(DEAD_COLLISION_MASK));
    entity_update(player, &components)
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x02 {f11: at}}`: when a death save came, on the world clock,
/// to the saved player's own client (OBSERVED 7 of 7, in the save's frame).
#[must_use]
pub fn death_save_update(own: u64, at: f64) -> RawMessage {
    let mut health = Body::new(wires::HEALTH).expect(IN_SCHEMA);
    health.set(11, Val::F64(at)).expect(IN_SCHEMA);
    entity_update(own, &[framed(&health)])
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x36 {f1: true}}`: the respawn gate open, to the player's own
/// client: right after its `WorldLocalPlayerLoaded` at every entry (OBSERVED PC, every entry of the
/// four captures), and again when a held respawn is allowed (ours). Its death screen's key asks to
/// respawn while f1 is true and the world clock is past f2 (FACT, `FUN_140741390`,
/// `FUN_140241930`), which stays 0.
#[must_use]
pub fn respawn_gate_open(own: u64) -> RawMessage {
    entity_update(own, &[respawn_gate(&[(1, Val::Bool(true))])])
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x36 {f1: false}}`: the respawn gate closed while the server
/// holds a dead player's respawn (a wave's, or a respawn delay), to its own client (ours: the PC
/// server never held one seen; the minigame's timed form sets f1 false with its death).
#[must_use]
pub fn respawn_gate_held(own: u64) -> RawMessage {
    entity_update(own, &[respawn_gate(&[(1, Val::Bool(false))])])
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x36 {f0: 0.0}}`: the death's 0x36 f0 back, first in a
/// respawn, in a frame of its own (OBSERVED PC 1/1, 0.17 s after its `RequestImmediateRespawn`).
#[must_use]
pub fn respawn_gate_reset(own: u64) -> RawMessage {
    entity_update(own, &[respawn_gate(&[(0, Val::F64(0.0))])])
}

/// `WORLD_SPAWN_ENTITY {0: tombstone, 1: <0x2E {f0 position, f6 facing}> <0x0C {f0 owner}>, 2:
/// player_tombstone, 3/4/5: cell}`: the tombstone a dead player leaves where it fell, its owner the
/// player's entity, after its `OnPlayerDeath` and before its death update; it goes with the
/// respawn as [`object_despawn`], in the teleport's frame (OBSERVED PC 1/1, the club world: these
/// 47 bytes of overrides). `extra`, a component's wire and body, goes after them: a delve's 0xCE
/// epitaph (ours, gap-1-10 §3: no death in the capture).
#[must_use]
pub fn tombstone_spawn(
    tombstone: u64,
    owner: u64,
    position: [f32; 3],
    yaw: f32,
    extra: Option<(u64, Vec<u8>)>,
) -> RawMessage {
    let mut team = Body::new(wires::TEAM).expect(IN_SCHEMA);
    team.set(0, Val::I64(owner.cast_signed())).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&transform(position, None, Some(yaw))).push(&team);
    if let Some((wire, body)) = extra {
        run.push_raw(wire, body);
    }
    object_spawn(tombstone, TOMBSTONE_PREFAB, run.bytes(), position)
}

/// The tombstone's prefab, `prefabs/player_tombstone` (OBSERVED PC; FACT in the install: its 0x4A
/// `interactive_player_tombstone.blueprint`).
pub const TOMBSTONE_PREFAB: &str = "player_tombstone";

/// `WORLD_ENTITY_UPDATE {0: player, 1: 0x26 {0: effect, 1: kind, 2: data}}` with the fields that
/// went from `was` to `now`: the player's liquid state, to it and the others (OBSERVED, the ship
/// capture).
#[must_use]
pub fn liquid_update(player: u64, was: Liquid, now: Liquid) -> RawMessage {
    let mut ground = Body::new(wires::GROUND).expect(IN_SCHEMA);
    if now.effect != was.effect {
        let id = now.effect.map_or(0, |effect| effect.0.cast_signed());
        ground.set(0, Val::I64(id)).expect(IN_SCHEMA);
    }
    if now.kind != was.kind {
        ground.set(1, Val::Int(now.kind.into())).expect(IN_SCHEMA);
    }
    if now.data != was.data {
        ground.set(2, Val::Int(now.data.into())).expect(IN_SCHEMA);
    }
    entity_update(player, &[framed(&ground)])
}

/// `WORLD_ENTITY_UPDATE {0: player, 1: <0x84 hide mask 0> <0x0A collision mask>}`: what the death
/// update changed, put back at a respawn after its `SetHealthLocal`, the mask
/// [`RESPAWN_COLLISION_MASK`] (OBSERVED PC 3 of 3; its 0x50 and 0x102 parts left out, ours).
#[must_use]
pub fn alive_update(player: u64) -> RawMessage {
    entity_update(
        player,
        &[
            hide_mask_component(0),
            collision_mask(RESPAWN_COLLISION_MASK),
        ],
    )
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: the components one after the other}`, each framed
/// `[uleb type][uleb length][body]` (OBSERVED, s1-gameplay-messages section 3.2).
#[must_use]
pub fn entity_update(entity: u64, components: &[Vec<u8>]) -> RawMessage {
    RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(entity)),
            RawField::bytes(1, components.concat()),
        ],
    }
}

/// The answer to a conveyance change (`SetClientMounted`, and the wing events while gliding):
/// `WORLD_ENTITY_UPDATE {0: rider, 1: <0xA2> <0x84>}`, to the other players with the slot
/// (OBSERVED: 88 to 162 ms after the request, the same set to the rider without the slot;
/// s7-net-events sections 8 and 15 item 1). trvd tells the rider's own client the 0x84 alone
/// (`crate::world::actions`: a kind told to it can land before its own kind pass and leave the
/// conveyance's speed out). The riding abilities in 0x102 come from the effect engine; a plain
/// mount changes no 0x0E (OBSERVED: the rider's client adds the conveyance's speed itself).
#[must_use]
pub fn conveyance_update(rider: u64, kind: i64, slot: Option<i64>, hide_mask: i64) -> RawMessage {
    entity_update(
        rider,
        &[
            conveyance_component(kind, slot),
            hide_mask_component(hide_mask),
        ],
    )
}

/// The answer to `HideEquipmentSlot`: `WORLD_ENTITY_UPDATE {0: player, 1: <0x84>}`, to the player
/// and the others (OBSERVED, s7-net-events section 15 item 1).
#[must_use]
pub fn hide_mask_update(player: u64, hide_mask: i64) -> RawMessage {
    entity_update(player, &[hide_mask_component(hide_mask)])
}

/// The rotation about the vertical axis by `yaw` radians as the kind-9 quaternion
/// `(0, sin(yaw/2), 0, cos(yaw/2))` (OBSERVED: x and z 0 in all 7,629 player rotations; INFERRED
/// for `SetInput`'s yaw).
#[must_use]
pub fn yaw_quaternion(yaw: f32) -> [f32; 4] {
    let half = yaw / 2.0;
    [0.0, half.sin(), 0.0, half.cos()]
}

/// The rotation by `yaw` about the vertical axis after `pitch` about the facing's left, `q_yaw ⊗
/// q_pitch`, as a 0xAE of f14 turns its projectile at each step: `(cos(yaw/2)·sin(pitch/2),
/// sin(yaw/2)·cos(pitch/2), −sin(yaw/2)·sin(pitch/2), cos(yaw/2)·cos(pitch/2))` (FACT
/// `FUN_140786630`).
#[must_use]
pub fn flight_quaternion(yaw: f32, pitch: f32) -> [f32; 4] {
    let (yaw_sin, yaw_cos) = (yaw / 2.0).sin_cos();
    let (pitch_sin, pitch_cos) = (pitch / 2.0).sin_cos();
    [
        yaw_cos * pitch_sin,
        yaw_sin * pitch_cos,
        -yaw_sin * pitch_sin,
        yaw_cos * pitch_cos,
    ]
}

/// The health component: f22 is the health as an `f64`.
pub use libretrv_entity::wires::HEALTH as HEALTH_COMPONENT;
/// The mob component whose field 0 flips at each start and stop: 4 while the mob moves, 16 while
/// it stands (OBSERVED raw values, s8-mob-motion section 3.3, zigzag 2 and 8; INFERRED: it picks
/// the walk or idle animation).
pub use libretrv_entity::wires::LOCOMOTION as MOB_MOTION_COMPONENT;

/// A delta of [`MOB_MOTION_COMPONENT`] with the locomotion state `state`: `58 04 00 <zigzag> 1e
/// 1e`, section 0's field 0 and an empty second section (OBSERVED, 2,531 starts with 2 and 2,642
/// stops with 8; s8-mob-motion section 3.3).
#[must_use]
pub fn mob_motion_component(state: i64) -> Vec<u8> {
    let mut locomotion = Delta::new(wires::LOCOMOTION).expect(IN_SCHEMA);
    // The client never writes the locomotion state (flag 0x1), and the
    // official server sent it at every start and stop of a mob (OBSERVED, above); the client's
    // reader takes it in a mob's updates (FACT).
    locomotion
        .set_observed(0, 0, Val::Int(state))
        .expect(IN_SCHEMA);
    framed_delta(&locomotion)
}

/// The locomotion state of a mob facing `yaw` and looking towards `look` that moves at `velocity`:
/// 8 standing, else where it looks against its facing in eighths of a turn, `state × 45° − 90°`,
/// the angle the client's `FUN_140778750` takes a state for: 2 ahead, 4 to the facing's +90°, 6
/// behind and 0 to its −90°.
///
/// The client moves a creature straight ahead whatever its state and shows the state (FACT,
/// `FUN_140778750` and `FUN_140776ba0`), turned to a `shootattack` target (`FUN_14061e2d0`,
/// `FUN_140613880`); the official firefly circled with 0 or 4 (OBSERVED, S1, s8-mob-attacks section
/// 8.2).
#[must_use]
pub fn mob_locomotion(yaw: f32, look: f32, velocity: [f32; 3]) -> i64 {
    if velocity[0].hypot(velocity[2]) <= 1e-3 {
        return 8;
    }
    let against = (look - yaw).rem_euclid(std::f32::consts::TAU);
    let eighths = ((against + std::f32::consts::FRAC_PI_2) / std::f32::consts::FRAC_PI_4).round();
    // An angle in [0, 2π) gives 2 to 10 eighths; the modulo keeps 0 to 7.
    (eighths as i64).rem_euclid(8)
}

/// The locomotion state ([`MOB_MOTION_COMPONENT`] section 0 field 0) the movement keys of a
/// player's `SetInput` select: 8 standing, else 2 forward (bit 0), 6 back (bit 1), 4 for bit 2, 0
/// for bit 3 and their diagonals (OBSERVED, 4,105 updates of the hub capture,
/// s7-net-events.md section 3.5; the formula is the client's, `FUN_140778750`).
#[must_use]
pub fn locomotion_state(keys: i64) -> i64 {
    let (forward, back) = (keys & 1 != 0, keys & 2 != 0);
    let (four, eight) = (keys & 4 != 0, keys & 8 != 0);
    match (
        forward && !back,
        back && !forward,
        four && !eight,
        eight && !four,
    ) {
        (true, _, true, _) => 3,
        (true, _, _, true) => 1,
        (true, ..) => 2,
        (_, true, true, _) => 5,
        (_, true, _, true) => 7,
        (_, true, ..) => 6,
        (_, _, true, _) => 4,
        (_, _, _, true) => 0,
        // Both side keys alone left the official state at 0 (4 times); trvd stands.
        _ => 8,
    }
}

/// What the others get when a player's movement keys change: `WORLD_ENTITY_UPDATE {0: player,
/// 1: 24 03 00 <zigzag keys> 1e, 58 04 00 <zigzag state> 1e 1e}` ([`locomotion_state`]), from which
/// the client animates the walk (FACT, `FUN_140775d70`; OBSERVED form and pairing, s7-net-events
/// section 3.5).
#[must_use]
pub fn input_update(player: u64, keys: i64) -> RawMessage {
    let mut input = Delta::new(wires::INPUT).expect(IN_SCHEMA);
    input.set_observed(0, 0, Val::Int(keys)).expect(IN_SCHEMA);
    let mut locomotion = Delta::new(wires::LOCOMOTION).expect(IN_SCHEMA);
    locomotion
        .set_observed(0, 0, Val::Int(locomotion_state(keys)))
        .expect(IN_SCHEMA);
    entity_update(player, &[framed_delta(&input), framed_delta(&locomotion)])
}

/// A mob's transform with position, velocity and rotation, the 49-byte form of every official
/// update of a moving mob: `2e 2f 0c 34 <p> 1c 34 <v> 6c 44 <q> 1e` (OBSERVED, 5,299 times;
/// s8-mob-motion section 3.2).
#[must_use]
pub fn mob_transform_component(position: [f32; 3], velocity: [f32; 3], yaw: f32) -> Vec<u8> {
    framed(&transform(position, Some(velocity), Some(yaw)))
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <mob_transform_component>}`: where a moving mob is, about once
/// a second and once after it stops (OBSERVED cadence 1.05 s, s8-mob-motion section 4.1).
#[must_use]
pub fn mob_position(entity: u64, position: [f32; 3], velocity: [f32; 3], yaw: f32) -> RawMessage {
    entity_update(entity, &[mob_transform_component(position, velocity, yaw)])
}

/// A mob's AI state as its 0x56, 0x0E and 0x76 deltas show it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MobState {
    /// Idle or wandering, back home.
    Idle,
    /// Chasing the player entity `target`.
    Chase {
        /// The target.
        target: u64,
    },
    /// It gave up and walks home, its walking slow on at `slow`.
    GiveUp {
        /// The slow (the data's `walk_slow`).
        slow: f32,
    },
    /// A walking minion goes to its owner: state 5, `follow` ([`walker_state`]).
    Follow,
    /// It died.
    Dead,
    /// A cave critter runs: state 9, `escape`, its `npcmovement` at `pace` (OBSERVED gap-1-9
    /// section 5: `00121e4eae039401ae011e1e081e`, entry 9 touched, with the 0x0E modifier).
    Escape {
        /// Its run pace (0x56 f21).
        pace: f32,
    },
    /// A cave critter stopped running: state 1, its `npcmovement` at `pace` (OBSERVED, the
    /// same section).
    Calm {
        /// Its walking pace (0x56 f12).
        pace: f32,
    },
}

/// The number of states in a mob's behaviour map (0x76 section 1 f0): idlewander, meleeattack,
/// heal and return (OBSERVED, s8-mob-motion section 3.3); a Titan's holds three ([`mob_state_of`]).
pub const MOB_STATES: u64 = 4;

/// The mob AI (0x56) naming its aggro target in f8, an int64 (0 for none), and in f18 whether it
/// has one; f18 is left out at death (OBSERVED: `86 01 <i64> a0 02 <0 or 2> 1e`, s8-mob-motion
/// section 3.3).
fn brain(target: u64, targeting: Option<bool>) -> Body {
    let mut brain = Body::new(wires::AI).expect(IN_SCHEMA);
    // The id's eight bytes as they are.
    brain.set(8, Val::I64(target as i64)).expect(IN_SCHEMA);
    if let Some(targeting) = targeting {
        brain.set(18, Val::Bool(targeting)).expect(IN_SCHEMA);
    }
    brain
}

/// The stat the slows act on: 8, `MovementSpeed` (OBSERVED in every slow).
const MOVEMENT_SPEED: i64 = 8;

/// The `npcmovement` slow (×`factor` on stat 8, `MovementSpeed`) as modifier
/// [`WALK_SLOW_KEY`] of the stats map (0x0E f1), added, or removed for `None` (OBSERVED,
/// s8-mob-motion section 3.3).
pub(crate) fn walk_slow(factor: Option<f32>) -> Delta {
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    if let Some(factor) = factor {
        let modifier = speed_modifier(
            libretrv_world::stats::op::MULTIPLY,
            Some(factor),
            "npcmovement",
            -1,
        );
        stats
            .insert_entry(1, WALK_SLOW_KEY, Val::Obj(modifier))
            .expect(IN_SCHEMA);
    } else {
        stats.remove_entry(1, WALK_SLOW_KEY).expect(IN_SCHEMA);
    }
    stats
}

/// A `ModData` on MovementSpeed as the official server wrote a mob's and an ally's: f0 the stat,
/// f1 `op` (`libretrv_world::stats::op`), f2 `amount` (left out for `None`, which a fresh entry reads
/// as 0), f3 `label`, f4 `source` (−1 for none) and f5 51 (OBSERVED, s8-mob-motion section 3.3 and
/// gear-items.md section 6.3), flags an ally's and a mob's context counts (FACT, the
/// `libretrv_world::stats` module).
fn speed_modifier(op: i64, amount: Option<f32>, label: &str, source: i64) -> Obj {
    let mut modifier = Obj::new()
        .with(0, Val::Int(MOVEMENT_SPEED))
        .with(1, Val::Int(op));
    if let Some(amount) = amount {
        modifier.put(0, 2, Val::F32(amount));
    }
    modifier
        .with(3, Val::Str(label.to_owned()))
        .with(4, Val::I64(source))
        .with(5, Val::Int(51))
}

/// The slow of a shot (×`factor` on `MovementSpeed`), added with its source, the mob's ability
/// `ability`, or removed for `None`: `{f0 8, f1 4, f2 factor, f4 ability}` with no name (OBSERVED,
/// each of the firefly's shots in S1, s8-mob-attacks section 8.2).
fn cast_slow(ability: u64, factor: Option<f32>) -> Delta {
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    if let Some(factor) = factor {
        let modifier = Obj::new()
            .with(0, Val::Int(MOVEMENT_SPEED))
            .with(1, Val::Int(4))
            .with(2, Val::F32(factor))
            // The id's eight bytes as they are.
            .with(4, Val::I64(ability as i64));
        stats
            .insert_entry(1, CAST_SLOW_KEY, Val::Obj(modifier))
            .expect(IN_SCHEMA);
    } else {
        stats.remove_entry(1, CAST_SLOW_KEY).expect(IN_SCHEMA);
    }
    stats
}

/// The mob's behaviour (`wire`, 0x76 but for a phoenix's) in the state `key` (section 0's f0), with
/// the entries `patched` of its map of `states` states (section 1's f0) touched with an empty f1,
/// as the official server sent them (OBSERVED, s8-mob-motion section 3.3; what the touch changes
/// is UNKNOWN).
fn behaviour(wire: u64, key: i64, patched: &[u64], states: u64) -> Delta {
    let mut behaviour = Delta::new(wire).expect(IN_SCHEMA);
    // The client never writes the state's key (flag 0x1), and the official
    // server sent it in every state change (OBSERVED, above); the client's reader takes it in a
    // mob's updates (FACT).
    behaviour
        .set_observed(0, 0, Val::Int(key))
        .expect(IN_SCHEMA);
    for &state in patched {
        let touched = Obj::new().with(1, Val::Obj(Obj::new()));
        behaviour
            .patch_entry(0, state, Val::Obj(touched))
            .expect(IN_SCHEMA);
    }
    if !patched.is_empty() {
        // The map keeps the states the patch does not name: the count is the map's size.
        behaviour.map_count(0, states).expect(IN_SCHEMA);
    }
    behaviour
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: ...}` that shows a change of the mob's AI state, in the
/// entity's component order (OBSERVED forms, s8-mob-motion section 3.3, s8-combat section 8.3):
///
/// | State | Components |
/// |---|---|
/// | chase | 0x56 target and flag 1, 0x0E slow off, 0x76 state 2 (`meleeattack`), entry 2 touched |
/// | give-up | 0x56 cleared, 0x0E slow on, 0x76 state 6 (`return`), entries 2 and 6 touched |
/// | idle (home again) | 0x76 state 1 (`idlewander`) |
/// | a walking minion's follow | 0x25C state 5 (`follow`; FACT `FUN_14074eb30`, OBSERVED the phoenix's) |
/// | dead | 0x56 cleared, 0x76 state 4, a key outside the map, entry 2 touched |
#[must_use]
pub fn mob_state(entity: u64, state: MobState) -> RawMessage {
    brain_state(entity, wires::BEHAVIOUR, MOB_STATES, state)
}

/// [`mob_state`] of a mob whose map holds `states` states: a Titan's three
/// (`MobCatalog::state_count`).
#[must_use]
pub fn mob_state_of(entity: u64, states: u64, state: MobState) -> RawMessage {
    brain_state(entity, wires::BEHAVIOUR, states, state)
}

/// [`mob_state_of`] on the state component `wire`: 0x76, or a cave critter's 0x21A
/// (`own_states_wire`; OBSERVED gap-1-9 section 5, its states on 0x21A).
#[must_use]
pub fn mob_state_on(entity: u64, wire: u64, states: u64, state: MobState) -> RawMessage {
    brain_state(entity, wire, states, state)
}

/// [`mob_state_of`] of a mob whose brain stands, a `turret`'s or an `immobile`'s
/// (`libretrv_world::mobs::Stance`): its chase takes no walking slow off, as it holds none, and
/// its idle clears 0x56, as a turret drops its target where it stands (OBSERVED delves capture:
/// no `npcmovement` in 1,621 updates of the spitsFire turrets, 379 of them with 0x56 and 0x76).
#[must_use]
pub fn standing_state(entity: u64, states: u64, state: MobState) -> RawMessage {
    let mut run = UpdateBuilder::new();
    match state {
        MobState::Idle => run.push(&brain(0, Some(false))).push_delta(&behaviour(
            wires::BEHAVIOUR,
            1,
            &[],
            states,
        )),
        MobState::Chase { target } => run.push(&brain(target, Some(true))).push_delta(&behaviour(
            wires::BEHAVIOUR,
            2,
            &[2],
            states,
        )),
        other => return mob_state_of(entity, states, other),
    };
    entity_update(entity, &[run.bytes()])
}

/// [`mob_state`] on the state component `wire`, a walking minion's brain's. A `minionMelee`'s map
/// has no `return` (FACT): it never gives up, and idle is where it lost its target (ours), so that
/// clears 0x56 as a give-up does.
#[must_use]
pub fn walker_state(entity: u64, wire: u64, state: MobState) -> RawMessage {
    brain_state(entity, wire, MOB_STATES, state)
}

/// [`walker_state`] with a map of `states` states.
fn brain_state(entity: u64, wire: u64, states: u64, state: MobState) -> RawMessage {
    let mut run = UpdateBuilder::new();
    match state {
        MobState::Idle if wire == wires::MINION_BEHAVIOUR => run
            .push(&brain(0, Some(false)))
            .push_delta(&behaviour(wire, 1, &[], states)),
        MobState::Idle => run.push_delta(&behaviour(wire, 1, &[], states)),
        MobState::Chase { target } => run
            .push(&brain(target, Some(true)))
            .push_delta(&walk_slow(None))
            .push_delta(&behaviour(wire, 2, &[2], states)),
        MobState::GiveUp { slow } => run
            .push(&brain(0, Some(false)))
            .push_delta(&walk_slow(Some(slow)))
            .push_delta(&behaviour(wire, 6, &[2, 6], states)),
        MobState::Follow => run.push_delta(&behaviour(wire, 5, &[], states)),
        // A critter's 0x21A has no dying state (OBSERVED gap-1-9 section 5).
        MobState::Dead if wire == wires::WANDER_BEHAVIOUR => run.push(&brain(0, None)),
        MobState::Dead => run
            .push(&brain(0, None))
            .push_delta(&behaviour(wire, 4, &[2], states)),
        MobState::Escape { pace } => run
            .push_delta(&walk_slow(Some(pace)))
            .push_delta(&behaviour(wire, 9, &[9], states)),
        MobState::Calm { pace } => run
            .push_delta(&walk_slow(Some(pace)))
            .push_delta(&behaviour(wire, 1, &[], states)),
    };
    entity_update(entity, &[run.bytes()])
}

/// The stat a mob's heal raises: 4, `HealthRegen` (OBSERVED, 176 of 176 heals).
const HEALTH_REGEN: i64 = 4;

/// The heal's label (OBSERVED, s8-mob-motion section 6.3).
const HEALING_LABEL: &str = "HealingState";

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x0E>, <0x76>}`: a mob home from its give-up heals (OBSERVED
/// aw and na, 176 of 176 arrivals): its walking slow at ×0, an `npcmovement` entry of no f2, and
/// [`HEAL_KEY`] `{f0 4 HealthRegen, f1 1 add, f2 regen, f3 "HealingState", f4 the mob, f5 51}`,
/// the sheet then holding `size` entries; 0x76 in state 3, `heal`. With no `regen` the heal's entry
/// goes alone (a heal its aggro ended; ours).
#[must_use]
pub fn mob_healing(entity: u64, regen: Option<f32>, size: u64) -> RawMessage {
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    if let Some(regen) = regen {
        let held = speed_modifier(libretrv_world::stats::op::MULTIPLY, None, "npcmovement", -1);
        let heal = Obj::new()
            .with(0, Val::Int(HEALTH_REGEN))
            .with(1, Val::Int(libretrv_world::stats::op::ADD))
            .with(2, Val::F32(regen))
            .with(3, Val::Str(HEALING_LABEL.to_owned()))
            // The id's eight bytes as they are.
            .with(4, Val::I64(entity as i64))
            .with(5, Val::Int(51));
        stats
            .insert_entry(1, WALK_SLOW_KEY, Val::Obj(held))
            .expect(IN_SCHEMA)
            .insert_entry(1, HEAL_KEY, Val::Obj(heal))
            .expect(IN_SCHEMA);
        stats.map_count(1, size).expect(IN_SCHEMA);
        run.push_delta(&stats)
            .push_delta(&behaviour(wires::BEHAVIOUR, 3, &[], MOB_STATES));
    } else {
        stats.remove_entry(1, HEAL_KEY).expect(IN_SCHEMA);
        stats.map_count(1, size).expect(IN_SCHEMA);
        run.push_delta(&stats);
    }
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x58>, <0x0E>, <0x76>}`: a healing mob is whole and idle
/// again (OBSERVED aw and na, one update at each heal's end): 0x58 standing, its walking slow back
/// at `slow` and [`HEAL_KEY`] removed, the sheet then holding `size` entries, 0x76 in state 1,
/// `idlewander`.
#[must_use]
pub fn mob_healed(entity: u64, slow: f32, size: u64) -> RawMessage {
    let mut stats = walk_slow(Some(slow));
    stats.remove_entry(1, HEAL_KEY).expect(IN_SCHEMA);
    stats.map_count(1, size).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&stats)
        .push_delta(&behaviour(wires::BEHAVIOUR, 1, &[], MOB_STATES));
    entity_update(entity, &[mob_motion_component(8), run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: ...}`: a Pinnacle's Titan's first update, in its birth's frame
/// (OBSERVED 103-463 capture, 8 of 8 births): 0x56 {f6 its floor's `search` where the
/// floor sets one, f8 the player it took, f18 whether it took one}, with one the slow and 0x76 in
/// its attack state.
#[must_use]
pub fn mob_awoke(entity: u64, search: Option<f32>, target: Option<u64>, slow: f32) -> RawMessage {
    let mut ai = Body::new(wires::AI).expect(IN_SCHEMA);
    if let Some(search) = search {
        ai.set(6, Val::F32(search)).expect(IN_SCHEMA);
    }
    if let Some(target) = target {
        // The id's eight bytes as they are.
        ai.set(8, Val::I64(target as i64)).expect(IN_SCHEMA);
    }
    ai.set(18, Val::Bool(target.is_some())).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&ai);
    if target.is_some() {
        run.push_delta(&walk_slow(Some(slow)))
            .push_delta(&behaviour(wires::BEHAVIOUR, 2, &[], MOB_STATES));
    }
    entity_update(entity, &[run.bytes()])
}

/// A turret's idle state `idleimmobilehostile`, by its key in 0x76's map (FACT, the turret's
/// states, `FUN_14074f4a0`).
pub const TURRET_IDLE: u64 = 1;

/// A turret's attack state `shootattackimmobile`, by its key (FACT, as [`TURRET_IDLE`]).
pub const TURRET_SHOOT: u64 = 2;

/// `WORLD_ENTITY_UPDATE {0: minion, 1: ...}` of a turret minion's target (OBSERVED, the plants of
/// the chloromancer golden): 0x56 f8 the target and f18 whether it has one, then
/// 0x76 in its state, [`TURRET_SHOOT`] with one, else [`TURRET_IDLE`].
#[must_use]
pub fn minion_target(entity: u64, target: Option<u64>) -> RawMessage {
    let state = if target.is_some() {
        TURRET_SHOOT
    } else {
        TURRET_IDLE
    };
    let mut run = UpdateBuilder::new();
    run.push(&brain(target.unwrap_or(0), Some(target.is_some())))
        .push_delta(&behaviour(
            wires::BEHAVIOUR,
            state.cast_signed(),
            &[],
            MOB_STATES,
        ));
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <0x2E {6: facing}>}`: a turn of what stands, beside its
/// `SetRotationLocal` (OBSERVED, the plants of the chloromancer golden).
#[must_use]
pub fn facing_update(entity: u64, yaw: f32) -> RawMessage {
    let mut transform = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
    transform
        .set(6, Val::Floats(yaw_quaternion(yaw).to_vec()))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&transform);
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x0E slow>}`: a shooting mob runs, its walking slow off (as at a
/// chase), or walks, the slow on at `slow`, the sheet holding `size` modifiers after it (INFERRED
/// that the client moves it so, s8-mob-attacks.md section 8.2; OBSERVED, the S1 fireflies).
#[must_use]
pub fn mob_pace(entity: u64, slow: Option<f32>, size: u64) -> RawMessage {
    let mut stats = walk_slow(slow);
    stats.map_count(1, size).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&stats);
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x0E>}`: a shooting mob's shot slows it, its ability
/// `ability` the slow's source, or stops slowing it (`None`); the sheet holds `size` modifiers after
/// the change, the walking slow ([`mob_pace`]) counted. The official server sent these at each of
/// the firefly's shots and 0.85 s later, `ce 01 ae 02 <key 1 or 3> 00 10 10 08 24 <0.6> 46 <ability>
/// 1e 08 1e` and `ce 01 ae 01 <its key, removed> 08 1e` (OBSERVED, s8-mob-attacks section 8.2).
#[must_use]
pub fn mob_cast(entity: u64, ability: u64, slow: Option<f32>, size: u64) -> RawMessage {
    let mut stats = cast_slow(ability, slow);
    stats.map_count(1, size).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&stats);
    entity_update(entity, &[run.bytes()])
}

/// The health component's delta: `02 0b e6 02 <f64> 1e` (OBSERVED for players' regeneration,
/// s8-mob-attacks section 5).
#[must_use]
pub fn health_component(health: f64) -> Vec<u8> {
    let mut body = Body::new(wires::HEALTH).expect(IN_SCHEMA);
    body.set(22, Val::F64(health)).expect(IN_SCHEMA);
    framed(&body)
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: <health_component>}`: the health bar's value, to the entity's
/// player and its viewers about every 1.05 s while it regenerates (OBSERVED, s8-mob-attacks
/// section 5).
#[must_use]
pub fn health_update(entity: u64, health: f64) -> RawMessage {
    entity_update(entity, &[health_component(health)])
}

/// `WORLD_SPAWN_ENTITY` of a dungeon's prop of prefab `asset` (data/biomes.yaml) at `position`:
/// its transform, and for a chest its tags and its health, as S1's (OBSERVED), without which a
/// chest is dead to the client (FACT, its 0x02 field 22; OBSERVED on the real client). A Cursed
/// Skulls totem names its `quest` in 0x166 s1 f0, which the client needs (FACT, `FUN_14082d350`;
/// OBSERVED, 21 of 21), and so does a Dark Heart, with its health 1 over its prefab's −1, which the
/// client takes for dead (OBSERVED, its full spawn's 0x02 f22 1.0, 27 of 27). A prism's is
/// [`prism_spawn`].
///
/// # Panics
///
/// Never: the components are the schema's (the tests build them).
#[must_use]
pub fn prop_spawn(
    entity: u64,
    asset: &str,
    prop: libretrv_world::dungeon_runs::Prop,
    position: [f32; 3],
    health: u8,
    quest: Option<u64>,
) -> RawMessage {
    use libretrv_entity::{Body, UpdateBuilder, Val};
    let mut transform = Body::new(0x2E).expect("in the schema");
    transform
        .set(0, Val::Floats(position.to_vec()))
        .expect("a position");
    let mut run = UpdateBuilder::new();
    run.push(&transform);
    use libretrv_world::dungeon_runs::Prop;
    if let Prop::Chest(biome, _) | Prop::OwnChest(biome, ..) = prop {
        let mut tags = Body::new(0xD4).expect("in the schema");
        tags.set(1, Val::List(vec![Val::Str(biome.name().to_owned())]))
            .expect("the tags");
        run.push(&tags);
    }
    let health = match prop {
        libretrv_world::dungeon_runs::Prop::DarkHeart => Some(1.0),
        _ => prop.is_chest().then_some(f64::from(health)),
    };
    if let Some(health) = health {
        let mut health_body = Body::new(wires::HEALTH).expect(IN_SCHEMA);
        health_body.set(22, Val::F64(health)).expect(IN_SCHEMA);
        run.push(&health_body);
    }
    if let Some(quest) = quest {
        let mut link = Body::new(0x166).expect(IN_SCHEMA);
        link.set_in(1, 0, Val::I64(quest.cast_signed()))
            .expect(IN_SCHEMA);
        run.push(&link);
    }
    object_spawn(entity, asset, run.bytes(), position)
}

/// `WORLD_SPAWN_ENTITY` of a Radiant prism of prefab `asset` at `position`, turned `yaw`, in form
/// A as the official's (OBSERVED, 185 of 185): its transform with its turn, its zone's tags (0xD4
/// f1, the Sky Realm's) and its health 1 over its prefab's −1. Its lifetime follows in its frame
/// ([`super::prism_lifetime`]).
#[must_use]
pub fn prism_spawn(entity: u64, asset: &str, position: [f32; 3], yaw: f32) -> RawMessage {
    use libretrv_entity::{Body, UpdateBuilder, Val};
    let mut transform = Body::new(0x2E).expect(IN_SCHEMA);
    transform
        .set(0, Val::Floats(position.to_vec()))
        .and_then(|t| t.set(6, Val::Floats(yaw_quaternion(yaw).to_vec())))
        .expect(IN_SCHEMA);
    let mut tags = Body::new(0xD4).expect(IN_SCHEMA);
    let world = libretrv_world::worlds::SKY_TAGS.map(|tag| Val::Str(tag.to_owned()));
    tags.set(1, Val::List(world.to_vec())).expect(IN_SCHEMA);
    let mut health = Body::new(wires::HEALTH).expect(IN_SCHEMA);
    health.set(22, Val::F64(1.0)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&transform).push(&tags).push(&health);
    object_spawn(entity, asset, run.bytes(), position)
}

/// The lock component (FACT, `LockComponent`) and the sign.
pub(crate) const LOCK: u64 = 0x172;
const SIGN_TEXT: u64 = 0xCE;

/// `WORLD_SPAWN_ENTITY` of a Shadow Tower vault in form A, as boom's Everdark vault (OBSERVED: its
/// transform, its health 1 over the prefab's −1, which the client takes for dead, and its lock):
/// its sign, which the client reads live (FACT, `FUN_14093c350`), and its lock whole, the
/// openings' begins `begun` in the recipient's world clock (`lock_body`).
#[must_use]
pub fn vault_spawn(
    entity: u64,
    asset: &str,
    at: [f32; 3],
    lock: &Lock,
    begun: &[f64],
) -> RawMessage {
    let mut health = Body::new(wires::HEALTH).expect(IN_SCHEMA);
    health.set(22, Val::F64(1.0)).expect(IN_SCHEMA);
    let mut sign = Body::new(SIGN_TEXT).expect(IN_SCHEMA);
    let [title, text] = lock.sign.clone().map(|key| Val::List(vec![Val::Str(key)]));
    sign.set(0, title)
        .expect(IN_SCHEMA)
        .set(1, text)
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&transform(at, None, None)).push(&health);
    // A lock with no sign of its own keeps its prefab's (the Everdark Vault's).
    if !lock.sign[0].is_empty() {
        run.push(&sign);
    }
    run.push_raw(LOCK, lock_body(lock, begun, true));
    object_spawn(entity, asset, run.bytes(), at)
}

/// `WORLD_SPAWN_ENTITY` of `asset` in form A with its transform at `at` alone.
pub(crate) fn lone_spawn(entity: u64, asset: &str, at: [f32; 3]) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push(&transform(at, None, None));
    object_spawn(entity, asset, run.bytes(), at)
}

/// `WORLD_ENTITY_UPDATE` of a vault's lock (`lock_body` but its keys); its f4, the only field
/// whose change makes the client set the lid again (FACT, `FUN_14025d170`), always.
#[must_use]
pub fn lock_update(vault: u64, lock: &Lock, begun: &[f64]) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_raw(LOCK, lock_body(lock, begun, false));
    entity_update(vault, &[run.bytes()])
}

/// The element tag of a vector of int64s, wire 6 (FACT, encoding.md section 3.1).
const INT64_ELEMENT: libretrv_content::binfab::Element =
    libretrv_content::binfab::Element::Scalar(6);

/// A vault's 0x172 (FACT; OBSERVED, boom): f4 its members, f10 those opening it
/// with their begins, f11 those through and, `whole`, f12 its keys, each giving its own loot item
/// ([`Lock::loot_of`]; the client reads f0 alone). f4 goes as the official server sent it, its policy's f1 alone over the
/// prefab's `Reserved`, written here: the schema holds no class for it, so libretrv-entity could not
/// give an empty list its int64 element tag, which the client checks (FACT).
pub(crate) fn lock_body(lock: &Lock, begun: &[f64], whole: bool) -> Vec<u8> {
    use libretrv_content::binfab::{Field, Object, Value, encode_field};
    let object = |number, value| {
        Value::Object(Object {
            fields: vec![Field { number, value }],
        })
    };
    let members = lock
        .reserved
        .iter()
        .map(|member| Value::Fixed64(member.0))
        .collect();
    let members = Value::Vector {
        items: members,
        element: INT64_ELEMENT,
        header_extra: 0,
    };
    let mut bytes = Vec::new();
    encode_field(
        &Field {
            number: 4,
            value: object(1, object(0, members)),
        },
        &mut bytes,
    );
    let id = |player: &EntityId| Val::I64(player.0.cast_signed());
    let opening = lock.opening.iter().zip(begun).map(|((player, _), &clock)| {
        Val::Obj(Obj::new().with(0, id(player)).with(1, Val::F64(clock)))
    });
    let mut body = Body::new(LOCK).expect(IN_SCHEMA);
    body.set(10, Val::List(opening.collect())).expect(IN_SCHEMA);
    body.set(11, Val::List(lock.opened.iter().map(id).collect()))
        .expect(IN_SCHEMA);
    if whole {
        let key = |key: &String| {
            let loot = Val::List(vec![Val::Str(lock.loot_of(key).to_owned())]);
            Val::Obj(Obj::new().with(0, Val::Str(key.clone())).with(1, loot))
        };
        body.set(12, Val::List(lock.keys.iter().map(key).collect()))
            .expect(IN_SCHEMA);
    }
    bytes.extend(body.encode());
    bytes
}

/// `WORLD_SPAWN_ENTITY` of a vault's loot item in form A, as boom's (OBSERVED: its transform and
/// 0x0C f0 and f1 its opener; its 0xD4 f1, scrubbed there, left out). Its prefab's 0x142 removes it
/// at once (INFERRED: f0 0 s), so trvd never despawns it.
#[must_use]
pub fn loot_item_spawn(entity: u64, asset: &str, owner: u64, at: [f32; 3]) -> RawMessage {
    let mut team = Body::new(wires::TEAM).expect(IN_SCHEMA);
    let owner = Val::I64(owner.cast_signed());
    team.set(0, owner.clone())
        .expect(IN_SCHEMA)
        .set(1, owner)
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&transform(at, None, None)).push(&team);
    object_spawn(entity, asset, run.bytes(), at)
}
