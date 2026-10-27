//! Entities and their components: the bodies troved builds and the messages that carry them
//! (`WORLD_ENTITY_UPDATE`, `WORLD_PLAYER_FULL_DATA`, `WORLD_PLAYER_REMOVED`,
//! `WORLD_SPAWN_ENTITY`, `WORLD_ENTITY_POSITION`). The updates of the game actions and of mobs
//! and combat are among them; the `events` module's docs say what they answer. The puppets and
//! the tests read these messages with [`crate::reading`].
//!
//! Component bodies are built with trove-entity against the component schema
//! (protocol/components/p1-103-457.yaml): whole with `Body`, in part with `Delta`, framed for
//! `WORLD_ENTITY_UPDATE` field 1 with `UpdateBuilder` (step 2.3 of docs/refactor.md). Every body
//! here has a fixed shape whatever the builder's input, so a refusal of the schema is a bug here,
//! which the tests catch (`builders_reproduce_the_observed_bytes`).

use std::time::Duration;

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawField, RawMessage, RawValue};
use trove_entity::{Body, Delta, Obj, UpdateBuilder, Val, wires};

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
pub use trove_entity::wires::QUICK_SLOT as QUICK_SLOT_COMPONENT;

/// The answer to `SetMode`: `WORLD_ENTITY_UPDATE {0: player, 1: 5e 03 10 <zigzag mode> 1e}`, field 1
/// the mode the player switched to (OBSERVED in 12 of 12, s7-net-events section 10, with the 0x84
/// hide mask that troved's `HideEquipmentSlot` answer already carries). The schema flags field 1
/// owner-only (0x2), yet `crate::world::actions` sends the update to the other players too: R7 of
/// docs/refactor.md, UNKNOWN, kept until owner check O3 shows a reason not to.
#[must_use]
pub fn build_mode_update(player: u64, mode: i64) -> RawMessage {
    let mut quick_slots = Body::new(wires::QUICK_SLOT).expect(IN_SCHEMA);
    quick_slots.set(1, Val::Int(mode)).expect(IN_SCHEMA);
    entity_update(player, &[framed(&quick_slots)])
}

/// Component type of an entity's transform in entity blobs and `WORLD_ENTITY_UPDATE`: field 0 the
/// position (`0c 34`, three f32), field 1 the velocity (`1c 34`), field 6 the rotation (`6c 44`,
/// a quaternion), the body ending `1e` (OBSERVED, s1-gameplay-messages sections 3.2 and 12.3).
pub use trove_entity::wires::TRANSFORM as TRANSFORM_COMPONENT;

/// Component type of a player's per-class data, whose field 2 is the active class, a zigzag
/// integer (OBSERVED: it equalled the class of every `SetClass` 0.1 to 0.16 s after it;
/// s1-gameplay-messages section 12.3).
pub use trove_entity::wires::CLASS as CLASS_COMPONENT;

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
/// given, the velocity and the facing (field 6, the quaternion of [`yaw_quaternion`], after the
/// velocity as in the mobs' 49-byte form). S1's position-only updates are 32 bytes, which this form
/// gives for a three-byte entity id (OBSERVED sizes; the body layout is read from them).
#[must_use]
pub fn transform_component(
    position: [f32; 3],
    velocity: Option<[f32; 3]>,
    yaw: Option<f32>,
) -> Vec<u8> {
    framed(&transform(position, velocity, yaw))
}

/// `WORLD_ENTITY_UPDATE {0: entity id, 1: transform component}`: how a client sees another
/// player move (OBSERVED, s1-gameplay-messages section 3.2). troved sends the position and
/// velocity of the mover's `MovementUpdate`, and its facing when given: S1's updates also carry a
/// rotation, which the real client's `MovementUpdate` does not (section 3.1), so troved takes it
/// from `SetInput`.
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
/// (docs/status.md, step 2.4) and deflates to a fraction of that.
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
/// entity is framed `[kind][zigzag id][uleb length of the rest][components]` (trove-entity's
/// `EntityBuilder`; OBSERVED for `WORLD_LOCAL_PLAYER_LOADED` field 2 and the entities of
/// `WORLD_PLAYER_FULL_DATA`, s1-gameplay-messages section 12.2): the entity the hub entry builds
/// for the others ([`crate::HubEntry::others_entity`]), the player's projected own entity, with
/// the 130 components the official entities had (the content INFERRED,
/// docs/research/protocol-map/entities.md section 2). [`zlib_unfinished`] compresses it.
///
/// OBSERVED: players arrive this way, one per flag-0 frame, never as a `WORLD_SPAWN_ENTITY`
/// (s1-gameplay-messages section 5).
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

/// Asset path of the hub's hostile mob, and of the cave spider: both born in form A in S1, with
/// override lists that differ only in the biome tag (docs/research/s7-spawn-and-chat.md section
/// 5.4).
pub const FAE: &str = "npc/fae_shadow_mwarrior";
/// See [`FAE`].
pub const SPIDER: &str = "npc/spider_brown";

/// The ability a melee mob's birth puts in slot 0, the basic melee attack (OBSERVED in the
/// births of S1; the prefabs spell the directory `NPC`, the official server `npc`, as this does:
/// s7-mob-assets.md sections 1.1 and 4).
pub const BASIC_ATTACK: &str = "abilities/npc/basic_attack_melee";

/// A melee mob's health at birth: 0x02 f22, equal to its MaxHealth (stat 2), 1,100 in the fae's
/// and the spider's births (OBSERVED, s7-spawn-and-chat.md section 3.2).
pub const MOB_HEALTH: u32 = 1100;

/// The name of a melee mob's attack state, key 2 of its 0x76 (OBSERVED).
pub const MELEE_STATE: &str = "meleeattack";

/// A mob an admin's `!spawn <name>` can place: the name the command takes, the asset path its
/// `WORLD_SPAWN_ENTITY` names (field 2, the client's prefab `prefabs/<path>.binfab`, over which
/// [`crate::world::content::MobCatalog`] builds its birth), and how it attacks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mob {
    /// The name `!spawn` takes: lower-case ASCII letters, digits and `_`.
    pub name: &'static str,
    /// `WORLD_SPAWN_ENTITY` field 2.
    pub asset_path: &'static str,
    /// The ability its birth puts in slot 0, its attack ([`BASIC_ATTACK`], or the firefly's shot;
    /// OBSERVED in the births).
    pub ability: &'static str,
    /// The name of its attack state in 0x76 ([`MELEE_STATE`], or the firefly's `shootattack`;
    /// OBSERVED in the births).
    pub attack_state: &'static str,
    /// Its health at birth, its MaxHealth ([`MOB_HEALTH`], or the firefly's 825; OBSERVED).
    pub health: u32,
    /// Its shot, for a mob that shoots; `None` for a melee mob.
    pub shot: Option<Shot>,
}

impl Eq for Mob {}

/// What a shooting mob's shot is beside its prefab's behaviour (OBSERVED for the firefly in S1,
/// docs/research/s8-mob-attacks.md sections 3 and 8.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// The bullet's prefab, field 2 of its `WORLD_SPAWN_ENTITY`.
    pub bullet: &'static str,
    /// The bullet's lifetime, 0xAE f2 of its spawn in seconds: the client removes it this much
    /// plus a second after it came (FACT, `FUN_140787340`).
    pub lifetime: Duration,
    /// Time between two shots.
    pub period: Duration,
    /// From the shot (`UseItemInSlot`) to the bullet's spawn.
    pub wind_up: Duration,
    /// The bullet's speed, in blocks per second.
    pub speed: u16,
    /// Its walking slow in a fight, the `npcmovement` modifier's factor while it walks round its
    /// target or away from it.
    pub walk_slow: f32,
    /// How long each shot slows it, from the shot.
    pub cast: Duration,
    /// The slow of a shot, its ability's modifier's factor.
    pub cast_slow: f32,
}

// The factors are the mob table's constants, never NaN, so equality is total.
impl Eq for Shot {}

/// The firefly's bullet (OBSERVED: 5 of 5 of the firefly's bullets in S1).
pub const FIREFLY_SHOT: Shot = Shot {
    bullet: "abilities/npc/firefly_shoot_bullet",
    lifetime: Duration::from_secs(1),
    period: Duration::from_millis(2000),
    wind_up: Duration::from_millis(525),
    speed: 45,
    walk_slow: 0.4,
    cast: Duration::from_millis(850),
    cast_slow: 0.6,
};

/// A melee mob of `asset_path` that `!spawn` calls `name`.
const fn melee(name: &'static str, asset_path: &'static str) -> Mob {
    Mob {
        name,
        asset_path,
        ability: BASIC_ATTACK,
        attack_state: MELEE_STATE,
        health: MOB_HEALTH,
        shot: None,
    }
}

/// Every mob `!spawn` knows, in the order `!help` lists them.
///
/// `fae` and `spider` are the two whose births S1 showed, the controls. The others are prefabs
/// that no client file names and that never spawned in the captures
/// (docs/research/s7-mob-assets.md section 4); they share the spider's 26-component layout (section
/// 5.1) and hold what the births write over in the same shape (section 5.4), so they are born
/// with the same overrides (INFERRED). `trex` names an ability and an animation the client lacks
/// (mob-assets section 4). `firefly` shoots: S1 showed its births in the adventure world, the
/// fae's eight components with its shot in slot 0, `shootattack` for its attack state and 825 for
/// its health (OBSERVED, docs/research/s8-mob-attacks.md section 8.2).
#[must_use]
pub fn mobs() -> &'static [Mob] {
    const MOBS: &[Mob] = &[
        melee("fae", FAE),
        melee("spider", SPIDER),
        melee("tortoise", "npc/tortoise_giant"),
        melee("tortoise_small", "npc/tortoise_small"),
        melee("hoppet", "npc/hoppet_greybox"),
        melee("howlug", "npc/howlug_greybox"),
        melee("trex", "npc/trex_dev"),
        Mob {
            name: "firefly",
            asset_path: "npc/bee_firefly",
            ability: "abilities/npc/firefly_shoot",
            attack_state: "shootattack",
            health: 825,
            shot: Some(FIREFLY_SHOT),
        },
        // The dungeons' bosses (`trove_world::dungeon_runs::boss_kind`), one `_boss` prefab of the
        // install per biome whose name fits it (ours; their own attacks are step W12's, until then
        // the basic melee attack).
        melee("boss_highlands", "npc/biped_death_knight_boss"),
        melee("boss_peaceful", "npc/biped_mushroom_boss"),
        melee("boss_undead", "npc/biped_wight_king_boss"),
        melee("boss_fae", "npc/biped_mushroom_cave_boss"),
        melee("boss_frontier", "npc/biped_cactusking_boss"),
        melee("boss_tundra", "npc/biped_yeti_boss"),
        melee("boss_candy", "npc/biped_candy_muffin_king_boss"),
        melee("boss_dragon", "npc/biped_lavaman_boss"),
        melee("boss_radiant", "npc/punchbot_boss"),
        melee("boss_dino", "npc/trog_dinoboss"),
        melee("boss_giantlands", "npc/biped_baleking_boss"),
        // The open ground's mobs by biome (`trove_world::spawner::kinds`): prefabs of
        // the install whose names fit the biome (ours; S1's highlands showed the spider, the
        // mushroom, the fae and the skeleton, OBSERVED). Each attacks with the basic melee attack.
        melee("mushroom", "npc/biped_mushroom"),
        melee("skeleton", "npc/biped_skeleton_bare"),
        melee("ladybug", "npc/beetle_ladybug"),
        melee("bee", "npc/bee"),
        melee("skeleton_knight", "npc/biped_skeleton_knight"),
        melee("skeleton_noble", "npc/biped_skeleton_noble"),
        melee("wildfae", "npc/fae_wildfae_mwarrior"),
        melee("wildfae_fighter", "npc/fae_wildfae_fwarrior"),
        melee("fae_spider", "npc/spider_fae"),
        melee("scarab", "npc/beetle_scarab"),
        melee("frostfae", "npc/fae_frostfae_mwarrior"),
        melee("icebeetle", "npc/beetle_icebeetle"),
        melee("tundra_bee", "npc/bee_tundra"),
        melee("candy_beetle", "npc/beetle_candy"),
        melee("candy_bee", "npc/bee_candy"),
        melee("lava_skeleton", "npc/biped_skeleton_drak_lava"),
        melee("firebug", "npc/beetle_firebug"),
        melee("radiant_fae", "npc/fae_radiant_melee"),
        melee("crystal_spider", "npc/spider_crystal"),
        melee("trog", "npc/trog_ape"),
        melee("jade_beetle", "npc/beetle_jade"),
        melee("viking_skeleton", "npc/biped_skeleton_viking"),
    ];
    MOBS
}

/// The mob of [`mobs`] named `name` (exactly), if any.
#[must_use]
pub fn mob(name: &str) -> Option<&'static Mob> {
    mobs().iter().find(|mob| mob.name == name)
}

/// The origin of the 16-block cell holding `position`, `floor(v / 16) * 16` on each axis: what
/// `WORLD_SPAWN_ENTITY` fields 3 to 5 and `WORLD_ENTITY_POSITION` fields 1 to 3 carry (OBSERVED
/// in 97 of 97 mob births, docs/research/s7-spawn-and-chat.md section 3.1). Saturates at the `i32`
/// range.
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
/// applied, the form-A spawn every new entity of S1 got (OBSERVED, docs/research/s7-spawn-and-chat.md
/// sections 2.1, 3.1 and 5.2). Field 0 travels as a wire-3 varint, as in every official spawn;
/// `position` gives the cell.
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
/// `position` goes away (an admin's `!despawn`). OBSERVED: the last message about a mob, after its
/// death or when it leaves view, with the spawn's cell for a mob that never moved, 14 to 22 bytes
/// (docs/research/s7-spawn-and-chat.md section 4.3). INFERRED: the client drops the mob's ability
/// entities with it.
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

/// An ally's health, its maximum health (stat 2) and current health (0x02 field 22); ours, as a
/// mob birth gives its health in both (OBSERVED, s7-spawn-and-chat section 3.2): an NPC whose
/// prefab leaves them at the constructor's is not alive to the client (FACT, the alive rule of
/// docs/research/protocol-map/alive-and-stats.md section 4).
pub const ALLY_HEALTH: f32 = 1000.0;

/// The stats of 0x0E f0 (FACT, 47).
const STAT_COUNT: u64 = 47;

/// `WORLD_SPAWN_ENTITY {0: ally, 1: overrides, 2: npc prefab, 3/4/5: cell}`: a player's ally of the
/// NPC prefab `npc` at `position` facing `yaw`, the form-A spawn S1's allies had in 94 of 263
/// (OBSERVED, docs/research/gear-items.md section 6.3). The overrides over its prefab, in their
/// order: the transform 0x2E {0: position, 6: rotation}; the team 0x0C {0: its player} (OBSERVED
/// in 205 of 263: a player of the world); the tags 0xD4 {1: [[`ALLY_TAG`]]} (STUB); its stats 0x0E
/// f0's stat 2 and its health 0x02 f22 at [`ALLY_HEALTH`], as a mob's birth sets them.
#[must_use]
pub fn ally_spawn(ally: u64, owner: u64, npc: &str, position: [f32; 3], yaw: f32) -> RawMessage {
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
    stats
        .set_index(0, STAT_COUNT, 2, Val::F32(ALLY_HEALTH))
        .expect(IN_SCHEMA);
    let mut health = Body::new(wires::HEALTH).expect(IN_SCHEMA);
    health
        .set(22, Val::F64(f64::from(ALLY_HEALTH)))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&moved)
        .push_delta(&team)
        .push_delta(&tags)
        .push_delta(&stats)
        .push(&health);
    object_spawn(ally, npc, run.bytes(), position)
}

/// The team every mob's bullet carries in 0x0C f1 (OBSERVED: 2 in all 31 mob bullets of S1).
pub const MOB_TEAM: i64 = 2;

/// `WORLD_SPAWN_ENTITY {0: bullet, 1: overrides, 2: prefab, 3/4/5: cell, 6: shooter, 7: n}`: a
/// mob's bullet `bullet` of the prefab `path`, leaving `position` at `velocity` facing `yaw`
/// (OBSERVED, every mob bullet of S1; docs/research/s8-mob-attacks.md section 8.2). The overrides
/// over its prefab, in their order: the transform 0x2E {0: position, 1: velocity, 6: rotation}; the
/// projectile 0xAE {1: `world_time`, the world clock's seconds at the spawn, 2: `lifetime`}; the
/// team 0x0C {0: the shooter, 1: [`MOB_TEAM`]}; and the predicted spawn 0x28 {0: true}. Field 6
/// names the shooter, which re-keys the client's own prediction only when it is the client's
/// player (FACT, `FUN_1404ebb50`), and field 7 is that prediction's id, a number of the bullet's
/// own for a mob's (OBSERVED: a different one per bullet).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn bullet_spawn(
    bullet: u64,
    shooter: u64,
    path: &str,
    position: [f32; 3],
    velocity: [f32; 3],
    yaw: f32,
    world_time: f64,
    lifetime: Duration,
) -> RawMessage {
    let mut transform = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
    transform
        .set(0, Val::Floats(position.to_vec()))
        .and_then(|t| t.set(1, Val::Floats(velocity.to_vec())))
        .and_then(|t| t.set(6, Val::Floats(yaw_quaternion(yaw).to_vec())))
        .expect(IN_SCHEMA);
    let mut projectile = Delta::new(wires::PROJECTILE).expect(IN_SCHEMA);
    // F2 of docs/refactor.md: the client never writes 0xAE f1 (flag 0x1); the official server
    // sent the world time there in every bullet spawn (OBSERVED, trove_entity's OBSERVED list).
    #[allow(clippy::cast_possible_truncation)]
    projectile
        .set_observed(0, 1, Val::F32(world_time as f32))
        .and_then(|p| p.set(2, Val::F32(lifetime.as_secs_f32())))
        .expect(IN_SCHEMA);
    let mut team = Delta::new(wires::TEAM).expect(IN_SCHEMA);
    let shooter_id = i64::try_from(shooter).unwrap_or(i64::MAX);
    team.set(0, Val::I64(shooter_id))
        .and_then(|t| t.set(1, Val::I64(MOB_TEAM)))
        .expect(IN_SCHEMA);
    let mut predicted = Delta::new(wires::PREDICTED).expect(IN_SCHEMA);
    predicted.set(0, Val::Bool(true)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&transform)
        .push_delta(&projectile)
        .push_delta(&team)
        .push_delta(&predicted);
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(bullet)),
        RawField::bytes(1, run.bytes()),
        RawField::text(2, path),
    ];
    fields.extend(cell_fields(3, position));
    fields.push(RawField::new(6, RawValue::Varint(shooter)));
    // A number of the bullet's own, below i64::MAX as the official ones were.
    let prediction = bullet.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 1;
    fields.push(RawField::new(7, RawValue::Varint(prediction)));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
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
/// vertical axis, written as 270° (INFERRED from the one OBSERVED pair, S1: `SetPlacement`'s
/// fourth parameter 1 and the spawn's quaternion (0, 0.707, 0, −0.707), which [`yaw_quaternion`]
/// gives for 3π/2; docs/research/s9-map-columns.md section 14).
#[must_use]
pub fn placed_object_yaw(rotation: u8) -> f32 {
    let quarters = f32::from(rotation % 4);
    (-quarters * std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU)
}

/// `WORLD_SPAWN_ENTITY {0: entity id, 1: transform, 2: path, 3/4/5: cell origin}`: a placed object
/// (a decoration, a crafting station) spawned from the client's own prefab `prefabs/<path>.binfab`
/// with a transform alone, the form-A spawn of S1's 273 placeables (OBSERVED: 271 carried only the
/// transform; docs/research/s7-spawn-and-chat.md section 5.5 and docs/research/s9-map-columns.md
/// section 14). With field 2 the client builds that prefab, whose own entity kind it keeps, and
/// reads field 1 over it as a bare component list (FACT, docs/research/protocol-map/entities.md
/// section 8), so no kind byte travels. It stands on `cell` ([`placed_object_position`]) turned
/// `rotation` quarter turns ([`placed_object_yaw`]); an unturned object carries no facing.
#[must_use]
pub fn placed_object_spawn(entity: u64, path: &str, cell: [i32; 3], rotation: u8) -> RawMessage {
    let position = placed_object_position(cell);
    let yaw = (!rotation.is_multiple_of(4)).then(|| placed_object_yaw(rotation));
    object_spawn(
        entity,
        path,
        transform_component(position, None, yaw),
        position,
    )
}

/// The conveyance component: field 1 the conveyance's collectable slot, field 2 its kind, both
/// zigzag scalars (OBSERVED, s7-net-events section 8; `SetClientMounted` field 4 is its id, 81).
pub use trove_entity::wires::CONVEYANCE as CONVEYANCE_COMPONENT;

/// The equipment component, whose field 2 is a vector of 53 integers, element 0 the mask of the
/// reasons the held equipment is hidden (OBSERVED, s7-net-events section 8;
/// `HideEquipmentSlot` field 4 is its id, 66).
pub use trove_entity::wires::EQUIPMENT as EQUIPMENT_COMPONENT;

/// Conveyance kind of a player on foot: -1 (`20 01`, OBSERVED).
pub const ON_FOOT: i64 = -1;

/// Conveyance kind while gliding on wings: 2 (`20 04`, OBSERVED); the exe's conveyance enum is
/// `Mount` 0, `Cart` 1, `Wings` 2, `Boat` 3 (s7-action-content section 2.5).
pub const WINGS_KIND: i64 = 2;

/// The wings' collectable slot, 13 (OBSERVED: `SetClientMounted (2, 13)`; `Wings` in the
/// equipment-slot enum).
pub const WINGS_SLOT: i64 = 13;

/// The `HideEquipmentSlot` reason a conveyance gives: 1 (OBSERVED in 51 of 51 with a conveyance;
/// build mode gives 8).
pub const CONVEYANCE_HIDE_REASON: i64 = 1;

/// The conveyance kind a collectable slot of `SetClientMounted` stands for: slot 12 (`Mount`) is
/// kind 0, slot 22 (`Cart`, the magrider) kind 1, slot 13 (`Wings`) kind 2 (OBSERVED pairs,
/// s7-net-events section 8). `None` for a slot S1 did not show (boats and sails among them).
#[must_use]
pub fn conveyance_kind(slot: i64) -> Option<i64> {
    match slot {
        12 => Some(0),
        22 => Some(1),
        WINGS_SLOT => Some(WINGS_KIND),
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
    let mut mount = Body::new(wires::CONVEYANCE).expect(IN_SCHEMA);
    if let Some(slot) = slot {
        mount.set(1, Val::Int(slot)).expect(IN_SCHEMA);
    }
    mount.set(2, Val::Int(kind)).expect(IN_SCHEMA);
    framed(&mount)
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
pub fn slot_hide_component(slot: u64, mask: i64) -> Vec<u8> {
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

/// The collision mask of a dead player (the PS4 server stub's death update, INFERRED for PC;
/// docs/research/ps4-stub.md section 4).
pub const DEAD_COLLISION_MASK: i64 = 0x30;

/// The hide-mask bit of a dead player, element 0 of 0x84 f2 (the stub's death update, INFERRED
/// for PC).
pub const DEAD_HIDE_MASK: i64 = 16;

/// The kind of block the PS4 stub's respawn puts the player in for a moment, 0x26 f1, before 0:
/// 59, a kind without collision (INFERRED for PC; why UNKNOWN).
pub const RESPAWN_GROUND_KIND: i64 = 59;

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

/// `WORLD_ENTITY_UPDATE` of a player's death, after its `OnPlayerDeath`, in the order of the PS4
/// server stub's death capture (INFERRED for PC; docs/research/ps4-stub.md section 4): to its own
/// client 0x36 {f0: -1.0}, the hide mask [`DEAD_HIDE_MASK`], 0x02 {f11: -10.0} and the collision
/// mask [`DEAD_COLLISION_MASK`]; to the others the hide mask and the collision mask, the shared
/// fields of these (0x02 f11 is the owner's alone, 0x36 f0's use is UNKNOWN). The stub's delta
/// also removes stat modifier 49, which a built player does not have; troved leaves it out.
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

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x36 {f1: true, f2: 0.0}}`: the respawn gate open, to the
/// dead player's own client. Its death screen's key asks to respawn once f1 is true and the world
/// clock is past f2 (FACT, `FUN_140741390`, `FUN_140241930`), so 0.0 opens it at once. The PS4 stub
/// never set them (its client's gate is UNKNOWN); troved sends this a while after the death
/// (`trove_world::combat::RESPAWN_DELAY`).
#[must_use]
pub fn respawn_gate_open(own: u64) -> RawMessage {
    entity_update(
        own,
        &[respawn_gate(&[(1, Val::Bool(true)), (2, Val::F64(0.0))])],
    )
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x36 {f0: 0.0, f1: false}}`: the respawn gate as a living
/// player's, first in a respawn (the stub's f0 0.0, INFERRED; f1 back to its default, ours).
#[must_use]
pub fn respawn_gate_closed(own: u64) -> RawMessage {
    entity_update(
        own,
        &[respawn_gate(&[(0, Val::F64(0.0)), (1, Val::Bool(false))])],
    )
}

/// `WORLD_ENTITY_UPDATE {0: own, 1: 0x26 {f1: kind}}`: the kind of block the player is in, which
/// the stub's respawn sets to [`RESPAWN_GROUND_KIND`] and then 0 (INFERRED for PC).
#[must_use]
pub fn ground_update(own: u64, kind: i64) -> RawMessage {
    let mut ground = Body::new(wires::GROUND).expect(IN_SCHEMA);
    ground.set(1, Val::Int(kind)).expect(IN_SCHEMA);
    entity_update(own, &[framed(&ground)])
}

/// `WORLD_ENTITY_UPDATE {0: player, 1: <0x84 hide mask 0> <0x0A collision mask>}`: what the death
/// update changed of the shared fields, put back at a respawn, to the player and the others
/// (ours: the stub's respawn sends neither, and the client's resurrection does not reset them,
/// FACT `FUN_1404912e0`).
#[must_use]
pub fn alive_update(player: u64) -> RawMessage {
    entity_update(
        player,
        &[hide_mask_component(0), collision_mask(COLLISION_MASK)],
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
/// `WORLD_ENTITY_UPDATE {0: rider, 1: <0xA2> <0x84>}`, to the rider without the slot and to the
/// other players with it (OBSERVED: 88 to 162 ms after the request, the same set to the others;
/// s7-net-events sections 8 and 15 item 1). The official answer also changes 0x50 (the weapon's
/// attachment), 0x102 (the mount's harvesting ability), 0x0E (speed) and sometimes 0x194; their
/// forms come from the player's own entity, which troved does not build (INFERRED: the conveyance
/// shows without them; UNKNOWN whether the client waits for them).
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
/// `(0, sin(yaw/2), 0, cos(yaw/2))`. OBSERVED: x and z are 0 in all 7,629 player rotations checked,
/// and `2·atan2(qy, qw)` follows the heading; INFERRED: this is how `SetInput`'s yaw becomes one
/// (s7-net-events section 5.3).
#[must_use]
pub fn yaw_quaternion(yaw: f32) -> [f32; 4] {
    let half = yaw / 2.0;
    [0.0, half.sin(), 0.0, half.cos()]
}

/// The health component: f22 is the health as an `f64`.
pub use trove_entity::wires::HEALTH as HEALTH_COMPONENT;
/// The mob component whose field 0 flips at each start and stop: 4 while the mob moves, 16 while
/// it stands (OBSERVED raw values, s8-mob-motion section 3.3, zigzag 2 and 8; INFERRED: it picks
/// the walk or idle animation).
pub use trove_entity::wires::LOCOMOTION as MOB_MOTION_COMPONENT;

/// A delta of [`MOB_MOTION_COMPONENT`] with the locomotion state `state`: `58 04 00 <zigzag> 1e
/// 1e`, section 0's field 0 and an empty second section (OBSERVED, 2,531 starts with 2 and 2,642
/// stops with 8; s8-mob-motion section 3.3).
#[must_use]
pub fn mob_motion_component(state: i64) -> Vec<u8> {
    let mut locomotion = Delta::new(wires::LOCOMOTION).expect(IN_SCHEMA);
    // F2 of docs/refactor.md: the client never writes the locomotion state (flag 0x1), and the
    // official server sent it at every start and stop of a mob (OBSERVED, above); the client's
    // reader takes it in a mob's updates (FACT, R1 of docs/refactor.md, settled 2026-10-23).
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
/// For a creature (entity kind 0x2C) the client moves the mob straight ahead whatever its state,
/// and shows the state (FACT, `FUN_140778750` and `FUN_140776ba0`): 6 plays `move_backward` with
/// the model turned half round, every other moving state `move_forward` with the model on its
/// facing, and 8 and 9 stand. While its `shootattack` state runs (`FUN_14061e2d0` sets the look
/// flag at +0x2C8, `FUN_140613880` keeps its target's middle at +0x2D0), a moving mob's upper body
/// (`Character|Upper AimAt IK`) and a standing mob's whole model turn to that target, by the angle
/// the client works out when the state changes. The official firefly circled with 0 or 4, its
/// target on that side (OBSERVED, S1, s8-mob-attacks section 8.2); a mob that looks ahead gets 2
/// moving, as every official chase and wander did.
#[must_use]
pub fn mob_locomotion(yaw: f32, look: f32, velocity: [f32; 3]) -> i64 {
    if velocity[0].hypot(velocity[2]) <= 1e-3 {
        return 8;
    }
    let against = (look - yaw).rem_euclid(std::f32::consts::TAU);
    let eighths = ((against + std::f32::consts::FRAC_PI_2) / std::f32::consts::FRAC_PI_4).round();
    // An angle in [0, 2π) gives 2 to 10 eighths; the modulo keeps 0 to 7.
    #[allow(clippy::cast_possible_truncation)]
    (eighths as i64).rem_euclid(8)
}

/// The locomotion state ([`MOB_MOTION_COMPONENT`] section 0 field 0) the movement keys of a
/// player's `SetInput` select: 8 standing, else the direction of the move against the facing, in
/// eighths of a turn, `state × 45° − 90°`: 2 forward (bit 0), 6 back (bit 1), 4 for bit 2, 0 for
/// bit 3, and their diagonals (OBSERVED, every pair of the official server's updates of another
/// player's 0x24 and 0x58 in the hub capture of 2026-10-21, 4,105 updates over 50 players:
/// docs/research/s7-net-events.md section 3.5; the formula is the client's, `FUN_140778750`).
/// Bits above 3 do not move the player.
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
        // Both side keys alone left the official state at 0 (4 times); troved stands.
        _ => 8,
    }
}

/// What the others get when a player's movement keys change: `WORLD_ENTITY_UPDATE {0: player,
/// 1: 24 03 00 <zigzag keys> 1e, 58 04 00 <zigzag state> 1e 1e}`, its input and the locomotion
/// state the keys select ([`locomotion_state`]); the client animates the player's walk from the
/// state (FACT, the locomotion component, `FUN_140775d70`). OBSERVED form and pairing: the
/// official server sent the two in one update 2,962 times in the hub capture, 0x24 in the 3-byte
/// form 3,737 of 4,905 times (s7-net-events section 3.5).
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobState {
    /// Idle or wandering, back home.
    Idle,
    /// Chasing the player entity `target`.
    Chase {
        /// The target.
        target: u64,
    },
    /// It gave up and walks home.
    GiveUp,
    /// It died.
    Dead,
}

/// The number of states in a mob's behaviour map (0x76 section 1 f0): idlewander, meleeattack,
/// heal and return, the count of every AI state patch (OBSERVED, s8-mob-motion section 3.3; the
/// four entries of the births, s7-spawn-and-chat section 3.2).
const MOB_STATES: u64 = 4;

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

/// The `npcmovement` slow of a mob's activation and give-up: ×0.3 on its movement speed, its
/// walking pace (OBSERVED, s8-mob-motion section 3.3).
pub const WALK_SLOW: f32 = 0.3;

/// The key of the walking slow in the stats' modifier map (0x0E f1): 0, the activation's
/// (OBSERVED). The official server put a shooter's ×0.4 under a new key at its first shot; troved
/// keeps it under 0 (ours: a key names the entry, s8-mob-attacks section 8.2).
const WALK_SLOW_KEY: u64 = 0;

/// The key of a shot's slow in the modifier map: 1, the one the official server gave a firefly's
/// first (OBSERVED); later ones took fresh keys, troved's take 1 again (ours).
const CAST_SLOW_KEY: u64 = 1;

/// The `npcmovement` slow (×`factor` on stat 8, `MovementSpeed`) as modifier 0 of the stats map
/// (0x0E f1), added, or removed for `None`: the activation adds it, a chase removes it so that the
/// mob runs at its full speed, and a give-up adds it again (OBSERVED, s8-mob-motion section 3.3).
fn walk_slow(factor: Option<f32>) -> Delta {
    let mut stats = Delta::new(wires::STATS).expect(IN_SCHEMA);
    if let Some(factor) = factor {
        // A `ModData`: f0 the stat, f1 4, f2 the factor, f3 the slow's name, f4 -1 and f5 51, as
        // the official server sent them (the meanings of f1, f4 and f5 UNKNOWN).
        let modifier = Obj::new()
            .with(0, Val::Int(MOVEMENT_SPEED))
            .with(1, Val::Int(4))
            .with(2, Val::F32(factor))
            .with(3, Val::Str("npcmovement".to_owned()))
            .with(4, Val::I64(-1))
            .with(5, Val::Int(51));
        stats
            .insert_entry(1, WALK_SLOW_KEY, Val::Obj(modifier))
            .expect(IN_SCHEMA);
    } else {
        stats.remove_entry(1, WALK_SLOW_KEY).expect(IN_SCHEMA);
    }
    stats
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

/// The mob's behaviour (0x76) in the state `key` (section 0's f0), with the entries `patched` of
/// the states map (section 1's f0) touched with an empty f1, as the official server sent them
/// (OBSERVED, s8-mob-motion section 3.3; what the touch changes is UNKNOWN).
fn behaviour(key: i64, patched: &[u64]) -> Delta {
    let mut behaviour = Delta::new(wires::BEHAVIOUR).expect(IN_SCHEMA);
    // F2 of docs/refactor.md: the client never writes the state's key (flag 0x1), and the official
    // server sent it in every state change (OBSERVED, above); the client's reader takes it in a
    // mob's updates (FACT, R1 of docs/refactor.md, settled 2026-10-23).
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
        behaviour.map_count(0, MOB_STATES).expect(IN_SCHEMA);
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
/// | dead | 0x56 cleared, 0x76 state 4, a key outside the map, entry 2 touched |
#[must_use]
pub fn mob_state(entity: u64, state: MobState) -> RawMessage {
    let mut run = UpdateBuilder::new();
    match state {
        MobState::Idle => run.push_delta(&behaviour(1, &[])),
        MobState::Chase { target } => run
            .push(&brain(target, Some(true)))
            .push_delta(&walk_slow(None))
            .push_delta(&behaviour(2, &[2])),
        MobState::GiveUp => run
            .push(&brain(0, Some(false)))
            .push_delta(&walk_slow(Some(WALK_SLOW)))
            .push_delta(&behaviour(6, &[2, 6])),
        MobState::Dead => run.push(&brain(0, None)).push_delta(&behaviour(4, &[2])),
    };
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x0E slow>}`: a shooting mob runs, its walking slow off (as at a
/// chase), or walks, the slow on at `slow`; the map's size after the change counts a shot's slow
/// too while `casting` ([`mob_cast`]). The client moves a creature at the speed its modifiers give
/// (INFERRED, trove_world::mobs "Shooters"); the official server changed the firefly's modifiers
/// in its fight (OBSERVED, 0x0E updates of the S1 fireflies).
#[must_use]
pub fn mob_pace(entity: u64, slow: Option<f32>, casting: bool) -> RawMessage {
    let mut stats = walk_slow(slow);
    stats
        .map_count(1, u64::from(slow.is_some()) + u64::from(casting))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&stats);
    entity_update(entity, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE {0: mob, 1: <0x0E>}`: a shooting mob's shot slows it, its ability
/// `ability` the slow's source, or stops slowing it (`None`); the map's size after the change counts
/// the walking slow too while `walking` ([`mob_pace`]). The official server sent these at each of
/// the firefly's shots and 0.85 s later, `ce 01 ae 02 <key 1 or 3> 00 10 10 08 24 <0.6> 46 <ability>
/// 1e 08 1e` and `ce 01 ae 01 <its key, removed> 08 1e` (OBSERVED, s8-mob-attacks section 8.2).
#[must_use]
pub fn mob_cast(entity: u64, ability: u64, slow: Option<f32>, walking: bool) -> RawMessage {
    let mut stats = cast_slow(ability, slow);
    stats
        .map_count(1, u64::from(slow.is_some()) + u64::from(walking))
        .expect(IN_SCHEMA);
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

/// The asset path of a dungeon's prop (OBSERVED, the chest and the completion portals S1's
/// cleared lair left, docs/research/w11-dungeons.md section 3).
#[must_use]
pub const fn prop_asset(prop: trove_world::dungeon_runs::Prop) -> &'static str {
    match prop {
        trove_world::dungeon_runs::Prop::Chest(_) => "gameplay/chest_quest_standard_small",
        trove_world::dungeon_runs::Prop::Completion => "portal_questcompleted",
        trove_world::dungeon_runs::Prop::Teleporter => "portal_dungeonbasic",
    }
}

/// `WORLD_SPAWN_ENTITY` of a dungeon's prop at `position`: its transform (0x2E f0), and for a
/// chest its tags (0xD4 f1) naming its biome and its health (0x02 f22, `health` hits left), as
/// S1's (OBSERVED: its completion portals carried their transform alone, its chest its
/// transform, `highlands` among its tags, its health 3.0 and an effect troved leaves out). The
/// chest's prefab holds a current health of -1, so a chest spawned without one is dead to the
/// client, which does not draw it (FACT, its 0x02 field 22; OBSERVED on rig 2, 2026-10-27).
///
/// # Panics
///
/// Never: the components are the schema's (the tests build them).
#[must_use]
pub fn prop_spawn(
    entity: u64,
    prop: trove_world::dungeon_runs::Prop,
    position: [f32; 3],
    health: u8,
) -> RawMessage {
    use trove_entity::{Body, UpdateBuilder, Val};
    let mut transform = Body::new(0x2E).expect("in the schema");
    transform
        .set(0, Val::Floats(position.to_vec()))
        .expect("a position");
    let mut run = UpdateBuilder::new();
    run.push(&transform);
    if let trove_world::dungeon_runs::Prop::Chest(biome) = prop {
        let mut tags = Body::new(0xD4).expect("in the schema");
        tags.set(1, Val::List(vec![Val::Str(biome.name().to_owned())]))
            .expect("the tags");
        run.push(&tags);
        let mut health_body = Body::new(wires::HEALTH).expect(IN_SCHEMA);
        health_body
            .set(22, Val::F64(f64::from(health)))
            .expect(IN_SCHEMA);
        run.push(&health_body);
    }
    object_spawn(entity, prop_asset(prop), run.bytes(), position)
}
