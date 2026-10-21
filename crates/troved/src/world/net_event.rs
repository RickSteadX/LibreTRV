//! `WORLD_NET_EVENT`: named game events with a typed parameter list, sent both ways on the world
//! connection (docs/research/p1-message-layer.md section 3.2, schema `messages/world.yaml`).
//!
//! The message carries the actor entity in field 0, the parameters in field 1, the event name in
//! field 2 and, in field 4, the id of the actor's component that handles the event (0, and the
//! field left out, for the entity itself; docs/research/s7-net-events.md section 3.2). The
//! parameters are a `NetEventParams` blob (`protocol/schemas/p1-103-455/blobs.yaml`, msg §1.11):
//! `[kind as zigzag varint][value]` pairs up to the end of the blob, with no count and no
//! terminator. trove-codec keeps blobs as bytes, so this module reads and writes the layout.
//! trove-client has its own copy for the client side; one codec in trove-codec could replace both.
//!
//! Source of every rule here: P1's encoder and parser as the message doc restates them, checked
//! against S1: all 324,397 net events of the capture parse with kinds 0, 1, 3 to 9 and 11, and
//! kind 9, which P1 does not know, is a quaternion (docs/research/s1-gameplay-messages.md section
//! 3.3). Kind 11 is a list, not P1's vec3 array: `16`, the count as a tagged kind-1 parameter, then
//! that many tagged parameters of any kind; all 337,318 net events of S1 and s1b parse this way
//! (OBSERVED, s7-net-events section 3.1). Where troved departs from P1's parser it says so: an
//! empty blob is no parameters (P1's parser refuses it, its encoder writes it), and parsing stops
//! at [`MAX_PARAMS`] parameters, [`MAX_PARAMS_IN_ALL`] counting those inside lists, and lists
//! nested [`MAX_LIST_DEPTH`] deep.
//!
//! What troved does with an event is decided in `crate::world::game`, `crate::world::actions` and
//! `crate::protocol`: `SetClass` switches the player's class, `MovementUpdate` moves it, the game
//! actions of [`ACTION_EVENTS`] are answered or relayed, every other name is logged with its
//! parameter kinds ([`describe_kinds`]) and ignored.

use std::fmt;

use bytes::Bytes;
use trove_codec::wire::{Reader, Writer};

/// The event that switches the player's class (P1's hotkeys, msg §3.2).
pub const SET_CLASS: &str = "SetClass";

/// Field 4 of `SetClass`, "from real captures" according to P1 (msg §3.2), and of the server's
/// answers to it (OBSERVED, s1-gameplay-messages section 4.3).
pub const SET_CLASS_CONSTANT: u32 = 10;

/// The server's class-switch answers to the switcher, in order (OBSERVED,
/// s1-gameplay-messages section 4.3; `crate::protocol::class_switch_reply`).
pub const PLAY_INIT_SOUND: &str = "PlayInitSound";
/// See [`PLAY_INIT_SOUND`].
pub const ON_CLASS_CHANGE_COMPLETE: &str = "OnClassChangeComplete";
/// See [`PLAY_INIT_SOUND`].
pub const ON_SUBCLASS_CHANGE_COMPLETE: &str = "OnSubclassChangeComplete";

/// The real client's movement tick, sent every 0.205 s whether the player moves or not
/// (OBSERVED, s1-gameplay-messages section 3.1).
pub const MOVEMENT_UPDATE: &str = "MovementUpdate";

/// The server's answer to each `MovementUpdate`, to the mover only (OBSERVED).
pub const CONFIRM: &str = "Confirm";

/// Field 4 of `MovementUpdate` and `Confirm` (OBSERVED).
pub const MOVEMENT_CONSTANT: u32 = 28;

/// Most parameters read from one blob. P1's events carry at most four; anything longer is refused
/// rather than parsed (troved's own bound).
pub const MAX_PARAMS: usize = 64;

/// Most parameters read from one blob counting those inside lists, so that memory stays bounded
/// whatever the blob's size (troved's own bound; S1's largest list held a few vectors).
pub const MAX_PARAMS_IN_ALL: usize = 4096;

/// Deepest nesting of lists (kind 11) read: a list at the top is depth 1. S1 shows no nested list;
/// troved's own bound, which keeps the reader's recursion short.
pub const MAX_LIST_DEPTH: usize = 8;

/// One parameter of a `NetEventParams` blob, by kind (blobs.yaml, `net_event_param_kind`).
#[derive(Clone, PartialEq)]
pub enum Param {
    /// Kind 0: a signed integer, zigzag varint.
    Int(i64),
    /// Kind 1: an unsigned integer or a bool, varint.
    Uint(u64),
    /// Kind 3: a signed 64-bit integer, 8 bytes little-endian.
    Int64(i64),
    /// Kind 4: a string, varint length and bytes. It may hold a player name, so `Debug` shows its
    /// length only.
    Text(Bytes),
    /// Kind 5: an `f32`, 4 bytes little-endian.
    F32(f32),
    /// Kind 6: an `f64`, 8 bytes little-endian.
    F64(f64),
    /// Kind 7: three `f32`, 12 bytes little-endian.
    Vec3f([f32; 3]),
    /// Kind 8: three zigzag varints.
    Vec3([i64; 3]),
    /// Kind 9: four `f32`, 16 bytes little-endian, a unit quaternion (OBSERVED in S1's
    /// `SetRotationLocal`; P1 does not know the kind).
    Quat([f32; 4]),
    /// Kind 11: a list, `16`, the count as a tagged kind-1 parameter (`02 <n>`), then n tagged
    /// parameters of any kind (OBSERVED, s7-net-events section 3.1: `Deconstruct`'s
    /// `(list[int], list[int], i64)` and `DamageBlocks`' `(list[vec3])`).
    List(Vec<Param>),
}

impl fmt::Debug for Param {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(value) => write!(f, "Int({value})"),
            Self::Uint(value) => write!(f, "Uint({value})"),
            Self::Int64(value) => write!(f, "Int64({value})"),
            Self::Text(text) => write!(f, "Text(<{} bytes>)", text.len()),
            Self::F32(value) => write!(f, "F32({value})"),
            Self::F64(value) => write!(f, "F64({value})"),
            Self::Vec3f(value) => write!(f, "Vec3f({value:?})"),
            Self::Vec3(value) => write!(f, "Vec3({value:?})"),
            Self::Quat(value) => write!(f, "Quat({value:?})"),
            Self::List(values) => write!(f, "List(<{} entries>)", values.len()),
        }
    }
}

impl Param {
    /// The kind number this parameter is written with.
    #[must_use]
    pub fn kind(&self) -> i64 {
        match self {
            Self::Int(_) => 0,
            Self::Uint(_) => 1,
            Self::Int64(_) => 3,
            Self::Text(_) => 4,
            Self::F32(_) => 5,
            Self::F64(_) => 6,
            Self::Vec3f(_) => 7,
            Self::Vec3(_) => 8,
            Self::Quat(_) => 9,
            Self::List(_) => 11,
        }
    }

    /// The kind's name, as `enums/net_event_param_kind.yaml` gives it; a list names the kinds of
    /// its entries (`list[int, int]`). For logs: never a value.
    #[must_use]
    pub fn kind_name(&self) -> String {
        let name = match self {
            Self::Int(_) => "int",
            Self::Uint(_) => "uint",
            Self::Int64(_) => "int64",
            Self::Text(_) => "string",
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
            Self::Vec3f(_) => "vec3f",
            Self::Vec3(_) => "vec3",
            Self::Quat(_) => "quaternion",
            Self::List(entries) => return format!("list[{}]", kind_names(entries)),
        };
        name.to_owned()
    }

    /// The value as a signed integer, for the integer kinds (a `Uint` above `i64::MAX` is not).
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(value) | Self::Int64(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }
}

/// Why a parameter blob does not read. Messages name positions and kinds, never values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ParamsError {
    /// A kind no known parameter uses: 2, 10, 12 and up, or negative (msg §1.11; S1 shows kind 9).
    #[error("parameter {index} has kind {kind}, which no known parameter uses")]
    UnknownKind {
        /// The parameter's position.
        index: usize,
        /// The kind read.
        kind: i64,
    },
    /// The blob ends inside a parameter.
    #[error("parameter {index} is cut short")]
    Truncated {
        /// The parameter's position.
        index: usize,
    },
    /// More than [`MAX_PARAMS`] parameters, or more than [`MAX_PARAMS_IN_ALL`] counting those
    /// inside lists.
    #[error("more than {MAX_PARAMS} parameters, or {MAX_PARAMS_IN_ALL} counting those in lists")]
    TooMany,
    /// A list whose count is not a kind-1 parameter.
    #[error("parameter {index} is a list whose count is not an unsigned parameter")]
    ListCount {
        /// The parameter's position (the outermost list's, for a list inside a list).
        index: usize,
    },
    /// A list of more entries than the blob could hold.
    #[error("parameter {index} is a list of more entries than the blob holds")]
    ListTooLong {
        /// The parameter's position (the outermost list's, for a list inside a list).
        index: usize,
    },
    /// Lists nested deeper than [`MAX_LIST_DEPTH`].
    #[error("parameter {index} nests lists more than {MAX_LIST_DEPTH} deep")]
    ListTooDeep {
        /// The parameter's position (the outermost list's).
        index: usize,
    },
}

/// Reads a `NetEventParams` blob. Never panics, whatever the input; work and memory are bounded by
/// the blob's size, [`MAX_PARAMS`], [`MAX_PARAMS_IN_ALL`] and [`MAX_LIST_DEPTH`].
///
/// # Errors
///
/// [`ParamsError`] for an unknown kind, a cut-short value, too many parameters, or a list that is
/// malformed, too long or nested too deep.
pub fn parse_params(blob: &[u8]) -> Result<Vec<Param>, ParamsError> {
    let mut reader = Reader::new(blob);
    let mut budget = MAX_PARAMS_IN_ALL;
    let mut params = Vec::new();
    while !reader.is_empty() {
        let index = params.len();
        if index >= MAX_PARAMS {
            return Err(ParamsError::TooMany);
        }
        params.push(read_param(&mut reader, blob, index, 0, &mut budget)?);
    }
    Ok(params)
}

/// One tagged parameter. `index` is the top-level position errors name, `depth` the number of
/// lists around it, `budget` what is left of [`MAX_PARAMS_IN_ALL`].
fn read_param(
    reader: &mut Reader<'_>,
    blob: &[u8],
    index: usize,
    depth: usize,
    budget: &mut usize,
) -> Result<Param, ParamsError> {
    *budget = budget.checked_sub(1).ok_or(ParamsError::TooMany)?;
    let short = |_| ParamsError::Truncated { index };
    let kind = reader.read_zigzag().map_err(short)?;
    let param = match kind {
        0 => Param::Int(reader.read_zigzag().map_err(short)?),
        1 => Param::Uint(reader.read_varint().map_err(short)?),
        3 => Param::Int64(i64::from_le_bytes(fixed(reader, index)?)),
        4 => {
            let range = reader.read_length_delimited().map_err(short)?;
            Param::Text(Bytes::copy_from_slice(blob.get(range).unwrap_or_default()))
        }
        5 => Param::F32(f32::from_le_bytes(fixed(reader, index)?)),
        6 => Param::F64(f64::from_le_bytes(fixed(reader, index)?)),
        7 => {
            let bytes: [u8; 12] = fixed(reader, index)?;
            let at =
                |i: usize| f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
            Param::Vec3f([at(0), at(4), at(8)])
        }
        8 => Param::Vec3(vec3(reader, index)?),
        9 => {
            let bytes: [u8; 16] = fixed(reader, index)?;
            let at =
                |i: usize| f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
            Param::Quat([at(0), at(4), at(8), at(12)])
        }
        11 => {
            if depth >= MAX_LIST_DEPTH {
                return Err(ParamsError::ListTooDeep { index });
            }
            // The count is itself a tagged parameter, of kind 1.
            if reader.read_zigzag().map_err(short)? != 1 {
                return Err(ParamsError::ListCount { index });
            }
            let count = reader.read_varint().map_err(short)?;
            // Each entry takes at least two bytes (its kind and a byte of value), so a count the
            // rest cannot hold, or one beyond the budget, is refused before anything is allocated.
            let fits = reader.remaining() / 2;
            let count = usize::try_from(count)
                .ok()
                .filter(|&count| count <= fits && count <= *budget)
                .ok_or(ParamsError::ListTooLong { index })?;
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                entries.push(read_param(reader, blob, index, depth + 1, budget)?);
            }
            Param::List(entries)
        }
        other => return Err(ParamsError::UnknownKind { index, kind: other }),
    };
    Ok(param)
}

fn fixed<const N: usize>(reader: &mut Reader<'_>, index: usize) -> Result<[u8; N], ParamsError> {
    let bytes = reader
        .read_slice(N)
        .map_err(|_| ParamsError::Truncated { index })?;
    let mut out = [0u8; N];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn vec3(reader: &mut Reader<'_>, index: usize) -> Result<[i64; 3], ParamsError> {
    let mut out = [0i64; 3];
    for value in &mut out {
        *value = reader
            .read_zigzag()
            .map_err(|_| ParamsError::Truncated { index })?;
    }
    Ok(out)
}

/// Writes a `NetEventParams` blob, the inverse of [`parse_params`]. An empty list gives an empty
/// blob, as P1's encoder writes it (msg §1.11).
#[must_use]
pub fn encode_params(params: &[Param]) -> Vec<u8> {
    let mut out = Writer::with_capacity(4 * params.len());
    for param in params {
        write_param(&mut out, param);
    }
    out.into_vec()
}

fn write_param(out: &mut Writer, param: &Param) {
    out.zigzag(param.kind());
    match param {
        Param::Int(value) => {
            out.zigzag(*value);
        }
        Param::Uint(value) => {
            out.varint(*value);
        }
        Param::Int64(value) => {
            out.bytes(&value.to_le_bytes());
        }
        Param::Text(text) => {
            out.length_delimited(text);
        }
        Param::F32(value) => {
            out.bytes(&value.to_le_bytes());
        }
        Param::F64(value) => {
            out.bytes(&value.to_le_bytes());
        }
        Param::Vec3f(values) => {
            for value in values {
                out.bytes(&value.to_le_bytes());
            }
        }
        Param::Vec3(values) => {
            for value in values {
                out.zigzag(*value);
            }
        }
        Param::Quat(values) => {
            for value in values {
                out.bytes(&value.to_le_bytes());
            }
        }
        Param::List(entries) => {
            // The count as a tagged kind-1 parameter, then the entries.
            let count = u64::try_from(entries.len()).unwrap_or(u64::MAX);
            write_param(out, &Param::Uint(count));
            for entry in entries {
                write_param(out, entry);
            }
        }
    }
}

/// The kinds of `params` for a log line, comma-separated (`uint, int`, `list[int], int64`): never a
/// value, since parameters can hold player names.
#[must_use]
pub fn kind_names(params: &[Param]) -> String {
    params
        .iter()
        .map(Param::kind_name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The kinds of a `NetEventParams` blob for a log line: [`kind_names`], `none` for an empty blob,
/// or why the blob does not read (positions and kinds only).
#[must_use]
pub fn describe_kinds(blob: &[u8]) -> String {
    match parse_params(blob) {
        Ok(params) if params.is_empty() => "none".to_owned(),
        Ok(params) => kind_names(&params),
        Err(error) => format!("unreadable: {error}"),
    }
}

/// The class number of a `SetClass` event: its first parameter, an integer (P1 writes
/// `int class, uint 0`; msg §3.2). INFERRED: any integer kind is taken, and the second parameter,
/// whose meaning is unknown (P1 always sends 0), is ignored. `None` when the first parameter is
/// missing or not an integer.
#[must_use]
pub fn set_class_number(params: &[Param]) -> Option<i64> {
    params.first()?.as_i64()
}

/// The parameters of a `SetClass` event as P1 and the real client send it: `(int class, uint 0)`
/// (P1; OBSERVED in S1, s1-gameplay-messages section 4.1). For test clients.
#[must_use]
pub fn set_class_params(class: i64) -> Vec<u8> {
    encode_params(&[Param::Int(class), Param::Uint(0)])
}

/// A `MovementUpdate` as the real client sends it (OBSERVED, s1-gameplay-messages section 3.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementUpdate {
    /// Where the player stands, in blocks, y up.
    pub position: [f32; 3],
    /// Its velocity, in blocks per second.
    pub velocity: [f32; 3],
    /// The client's clock in seconds, which `Confirm` repeats.
    pub time: f64,
    /// Seconds since the previous `MovementUpdate`.
    pub interval: f32,
}

/// Reads `MovementUpdate`'s parameters: vec3f position, vec3f velocity, f64 time, f32 interval,
/// 40 bytes (OBSERVED). `None` for any other list.
#[must_use]
pub fn movement_update(params: &[Param]) -> Option<MovementUpdate> {
    match params {
        [
            Param::Vec3f(position),
            Param::Vec3f(velocity),
            Param::F64(time),
            Param::F32(interval),
        ] => Some(MovementUpdate {
            position: *position,
            velocity: *velocity,
            time: *time,
            interval: *interval,
        }),
        _ => None,
    }
}

/// The parameters of a [`MovementUpdate`], for test clients.
#[must_use]
pub fn movement_update_params(update: &MovementUpdate) -> Vec<u8> {
    encode_params(&[
        Param::Vec3f(update.position),
        Param::Vec3f(update.velocity),
        Param::F64(update.time),
        Param::F32(update.interval),
    ])
}

// ----- game actions (docs/research/s7-net-events.md; crate::world::actions) --------------------

/// The client's world ping, `(f64 client time, f64 0.0)`, about every 0.2 s, and the server's
/// answer of the same name (OBSERVED, s7-net-events section 5.1).
pub const PING: &str = "Ping";
/// The client's close of a server `Ping`, `(f64, f64)`; it needs no answer (OBSERVED).
pub const FINISH_PING: &str = "FinishPing";
/// Field 4 of `Ping` and `FinishPing`, and of the client's telemetry events.
pub const PING_COMPONENT: u32 = 84;

/// The server's world clock, `(f64 seconds)`, every 60 s on the world service entity (OBSERVED,
/// s7-net-events section 5.2).
pub const RECEIVE_WORLD_TIME_SYNCHRONIZATION: &str = "ReceiveWorldTimeSynchronization";
/// Field 4 of `ReceiveWorldTimeSynchronization`.
pub const WORLD_TIME_COMPONENT: u32 = 359;

/// The client's facing and keys, `(f32 0.0, f32 yaw, int keys, f32 1.0, f32 0.0)`, about every
/// 0.25 s (OBSERVED, s7-net-events section 5.3).
pub const SET_INPUT: &str = "SetInput";
/// Field 4 of `SetInput`.
pub const SET_INPUT_COMPONENT: u32 = 18;
/// How the others see a player's facing, `(quaternion)` (OBSERVED).
pub const SET_ROTATION_LOCAL: &str = "SetRotationLocal";
/// Field 4 of `SetRotationLocal` and `SetVelocity`: the transform component 0x2E.
pub const TRANSFORM_COMPONENT_ID: u32 = 23;
/// How the others see an entity's velocity, `(vec3f)`, on the transform component; the server
/// moves mobs with it (OBSERVED, docs/research/s7-spawn-and-chat.md section 4.2).
pub const SET_VELOCITY: &str = "SetVelocity";
/// A mob uses the item in one of its ability slots, `(uint slot)`, no field 4: how a mob's attack
/// shows (OBSERVED, s7-spawn-and-chat section 4.2, s7-net-events section 14).
pub const USE_ITEM_IN_SLOT: &str = "UseItemInSlot";
/// An entity's health after a hit, `(i64)`, on the health component (OBSERVED,
/// docs/research/s8-combat.md section 4.1).
pub const SET_HEALTH_LOCAL: &str = "SetHealthLocal";
/// An entity was hit, `(int, i64 attacker, i64 source, int)`, on the health component (OBSERVED).
pub const DAMAGE_RECEIVED: &str = "DamageReceived";
/// A mob dies, `(uint 2, vec3f facing, f32 1.0, f32 4.0)` (OBSERVED, s8-combat section 5).
pub const PLAY_DYING_EFFECTS: &str = "PlayDyingEffects";
/// The number over a target, to the attacker, `(i64, i64, i64 amount, int kind)` (OBSERVED).
pub const QUEUE_COMBAT_TEXT: &str = "QueueCombatText";
/// The damage a dealer did, to the dealer's player, `(i64 target, i64 amount)` (OBSERVED).
pub const ON_DAMAGE_DEALT: &str = "OnDamageDealt";
/// Sent with every hit on a player, `()` (OBSERVED, docs/research/s8-mob-attacks.md section 4.1).
pub const CANCEL_FISHING: &str = "CancelFishing";
/// An item RPC from the client, `(i64 item, string rpc, int component, i64 counter, string
/// payload)`, field 4 the container of the item (OBSERVED, s7-net-events section 9.1).
pub const RECEIVE_ITEM_RPC_FROM_CLIENT: &str = "ReceiveItemRPCFromClient";
/// The item RPC of a shot: `(vec3f origin, vec3f direction[, int])` in its payload (OBSERVED,
/// s8-combat section 3.4).
pub const SET_PROJECTILE_ORIGIN: &str = "SetProjectileOrigin";
/// The item RPC of a block placed, `(vec3 block, vec3, int, int)` in its payload, on the item's
/// placement component (OBSERVED, s7-net-events section 9.1; FACT layout,
/// docs/research/wire-decode-server-features.md section 1.1).
pub const SET_PLACEMENT: &str = "SetPlacement";
/// The item RPC of blocks hit by the block tool, `(list[vec3])` in its payload (OBSERVED).
pub const DAMAGE_BLOCKS: &str = "DamageBlocks";
/// The item RPC of a block the block tool took away, `(vec3)` in its payload (OBSERVED).
pub const CONFIRM_BLOCK_DESTRUCTION: &str = "ConfirmBlockDestruction";
/// The item RPC of the block the block tool aims at, `(vec3)` in its payload; no answer
/// (OBSERVED).
pub const SET_TARGET: &str = "SetTarget";
/// The item the player removes blocks with: its interaction carries `DamageBlocks`,
/// `ConfirmBlockDestruction` and `SetTarget` (OBSERVED, s7-net-events section 7.1).
pub const DELETE_BLOCK_ITEM: &str = "ability_delete_block";

/// The quick-slot mode, `(int mode)`: 1 when the player enters build mode, 0 when it leaves
/// (`KQuickSlotMode`: 0 Adventure, 1 Build, 2 PVP, 3 Discovery; OBSERVED, s7-net-events section 10).
pub const SET_MODE: &str = "SetMode";
/// Field 4 of `SetMode` and `SetQuickSlot`: the quick-slot component 0x5E.
pub const QUICK_SLOT_COMPONENT_ID: u32 = 47;

/// A jump, `(i64 jump counter)`, no field 4, sent with a `DisableWingsMovement` and relayed to
/// the others under the same names (OBSERVED, s7-net-events section 6).
pub const BEGIN_JUMP_WITH_ID: &str = "BeginJumpWithId";
/// The end of a jump, `(i64 jump counter)`, no field 4 (OBSERVED).
pub const END_JUMP_WITH_ID: &str = "EndJumpWithId";
/// Gliding ends (and every jump starts with it), `()` (OBSERVED).
pub const DISABLE_WINGS_MOVEMENT: &str = "DisableWingsMovement";
/// Gliding starts, `()` (OBSERVED).
pub const ENABLE_WINGS_MOVEMENT: &str = "EnableWingsMovement";
/// Field 4 of the two wing events: component 0x24C.
pub const WINGS_COMPONENT: u32 = 294;

/// Mounting and dismounting a conveyance, `(uint 2 or 0, int slot)` (OBSERVED, s7-net-events
/// section 8).
pub const SET_CLIENT_MOUNTED: &str = "SetClientMounted";
/// Field 4 of `SetClientMounted`: the conveyance component 0xA2.
pub const CONVEYANCE_COMPONENT_ID: u32 = 81;
/// Hiding or showing the held equipment, `(int 0, uint 2 or 0, int reason)` (OBSERVED).
pub const HIDE_EQUIPMENT_SLOT: &str = "HideEquipmentSlot";
/// `EquipItem (int global slot)`: the player chose the item in that inventory slot; the authority
/// binds it in the equipment component 0x84 (FACT, `FUN_1407c13f0`).
pub const EQUIP_ITEM: &str = "EquipItem";
/// Field 4 of `HideEquipmentSlot`: the equipment component 0x84.
pub const EQUIPMENT_COMPONENT_ID: u32 = 66;
/// A cooldown ended, `(string path, "", "")` (OBSERVED, s7-net-events section 8).
pub const COOLDOWN_COMPLETE: &str = "CooldownComplete";
/// Field 4 of `CooldownComplete`: the cooldown component 0x112.
pub const COOLDOWN_COMPONENT_ID: u32 = 137;

/// The client begins an interaction, `(i64 subject, i64 counter, string path)`, no field 4
/// (OBSERVED, s7-net-events section 7).
pub const BEGIN_OR_QUEUE_INTERACTION: &str = "BeginOrQueueInteraction";
/// The client ends a held interaction, `(i64 counter, string path)`, no field 4 (OBSERVED).
pub const END_OR_QUEUE_INTERACTION: &str = "EndOrQueueInteraction";
/// What the others see of an interaction's begin, `(i64 subject)`, no field 4 (OBSERVED).
pub const BEGIN_INTERACTION: &str = "BeginInteraction";
/// What the others see of an interaction's end, `()`, no field 4 (OBSERVED).
pub const END_INTERACTION: &str = "EndInteraction";
/// The server ends an interaction, `(i64 counter)`, no field 4 (OBSERVED).
pub const CANCEL_INTERACTION_RPC: &str = "CancelInteractionRPC";
/// The server moves the player, `(vec3f position, f32 0.0)`, no field 4 (OBSERVED, s7-net-events
/// section 7.3).
pub const TELEPORT_TO: &str = "TeleportTo";
/// The client's confirmation of a `TeleportTo`, `(vec3f position)`, no field 4 (OBSERVED).
pub const FINISH_TELEPORT: &str = "FinishTeleport";

/// The client events `crate::world::actions` answers, relays or takes without an answer.
pub const ACTION_EVENTS: [&str; 14] = [
    PING,
    FINISH_PING,
    SET_INPUT,
    BEGIN_JUMP_WITH_ID,
    END_JUMP_WITH_ID,
    DISABLE_WINGS_MOVEMENT,
    ENABLE_WINGS_MOVEMENT,
    SET_CLIENT_MOUNTED,
    HIDE_EQUIPMENT_SLOT,
    BEGIN_OR_QUEUE_INTERACTION,
    END_OR_QUEUE_INTERACTION,
    FINISH_TELEPORT,
    RECEIVE_ITEM_RPC_FROM_CLIENT,
    SET_MODE,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_class_matches_p1s_bytes() {
        // msg §1.11: SetClass with params (int 11, uint 0) encodes as 00 16 02 00.
        assert_eq!(set_class_params(11), [0x00, 0x16, 0x02, 0x00]);
        let params = parse_params(&[0x00, 0x16, 0x02, 0x00]).unwrap();
        assert_eq!(params, [Param::Int(11), Param::Uint(0)]);
        assert_eq!(set_class_number(&params), Some(11));
        assert_eq!(set_class_number(&[Param::Uint(3)]), Some(3));
        assert_eq!(set_class_number(&[Param::Int64(-2)]), Some(-2));
        assert_eq!(set_class_number(&[Param::F32(1.0)]), None);
        assert_eq!(set_class_number(&[]), None);
        assert_eq!(set_class_number(&[Param::Uint(u64::MAX)]), None);
    }

    #[test]
    fn every_kind_round_trips() {
        let params = vec![
            Param::Int(-5),
            Param::Uint(1 << 40),
            Param::Int64(i64::MIN),
            Param::Text(Bytes::from_static(b"a name")),
            Param::F32(1.5),
            Param::F64(-2.25),
            Param::Vec3f([1.0, -2.0, 3.5]),
            Param::Vec3([-1, 0, i64::MAX]),
            Param::Quat([0.0, 0.0, 0.0, 1.0]),
            Param::List(vec![Param::Vec3([1, 2, 3]), Param::Vec3([-4, -5, -6])]),
            Param::List(vec![
                Param::Int(1),
                Param::List(vec![Param::Text(Bytes::from_static(b"x"))]),
                Param::List(Vec::new()),
            ]),
        ];
        let blob = encode_params(&params);
        assert_eq!(parse_params(&blob).unwrap(), params);
        assert!(parse_params(&[]).unwrap().is_empty(), "no parameters");
        assert!(encode_params(&[]).is_empty());
        // Text values never reach Debug output.
        assert_eq!(format!("{:?}", params[3]), "Text(<6 bytes>)");
        assert_eq!(format!("{:?}", params[9]), "List(<2 entries>)");
    }

    #[test]
    fn kind_11_is_a_list_of_tagged_parameters() {
        // s7-net-events section 3.1: Deconstruct is (list[int], list[int], i64 station),
        // `16 02 01 00 <slot> 16 02 01 00 <n> 06 <i64>`.
        let mut deconstruct = vec![0x16, 0x02, 0x01, 0x00, 0x0a, 0x16, 0x02, 0x01, 0x00, 0x06];
        deconstruct.push(0x06);
        deconstruct.extend(70_000i64.to_le_bytes());
        let params = parse_params(&deconstruct).unwrap();
        assert_eq!(
            params,
            [
                Param::List(vec![Param::Int(5)]),
                Param::List(vec![Param::Int(3)]),
                Param::Int64(70_000),
            ]
        );
        assert_eq!(encode_params(&params), deconstruct);
        assert_eq!(kind_names(&params), "list[int], list[int], int64");
        // DamageBlocks' payload is (list[vec3]), `16 02 01 10 <x y z>`: the `02 01` the vec3-array
        // reading could not explain is the count.
        let damage = [0x16, 0x02, 0x01, 0x10, 0x80, 0x01, 0xa0, 0x01, 0x81, 0x01];
        let params = parse_params(&damage).unwrap();
        assert_eq!(params, [Param::List(vec![Param::Vec3([64, 80, -65])])]);
        assert_eq!(encode_params(&params), damage);
        assert_eq!(describe_kinds(&damage), "list[vec3]");
        assert_eq!(describe_kinds(&[]), "none");
        // The kinds a log line shows, never the values.
        let event = encode_params(&[
            Param::Uint(2),
            Param::Int(12),
            Param::Text(Bytes::from_static(b"Somebody")),
            Param::F64(1.5),
        ]);
        let described = describe_kinds(&event);
        assert_eq!(described, "uint, int, string, f64");
        assert!(!described.contains("Somebody"));
        assert_eq!(
            describe_kinds(&[0x04, 0x00]),
            "unreadable: parameter 0 has kind 2, which no known parameter uses"
        );
    }

    #[test]
    fn hostile_lists_are_refused_without_panicking() {
        // A count that is not a kind-1 parameter (P1's old reading: a bare varint).
        assert_eq!(
            parse_params(&[0x16, 0x01, 0x10, 0x00, 0x00, 0x00]),
            Err(ParamsError::ListCount { index: 0 })
        );
        // A count the blob cannot hold, at the top and inside a list.
        assert_eq!(
            parse_params(&[0x16, 0x02, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 0]),
            Err(ParamsError::ListTooLong { index: 0 })
        );
        assert_eq!(
            parse_params(&[0x00, 0x00, 0x16, 0x02, 0x01, 0x16, 0x02, 0x05, 0x00, 0x00]),
            Err(ParamsError::ListTooLong { index: 1 })
        );
        // Nesting: MAX_LIST_DEPTH lists read, one more is refused.
        let nested = |depth: usize| {
            let mut param = Param::Int(1);
            for _ in 0..depth {
                param = Param::List(vec![param]);
            }
            encode_params(&[param])
        };
        assert!(parse_params(&nested(MAX_LIST_DEPTH)).is_ok());
        assert_eq!(
            parse_params(&nested(MAX_LIST_DEPTH + 1)),
            Err(ParamsError::ListTooDeep { index: 0 })
        );
        // Deep nesting in a long blob stops at the bound, without recursing further.
        let deep: Vec<u8> = [0x16, 0x02, 0x01].repeat(100_000);
        assert_eq!(
            parse_params(&deep),
            Err(ParamsError::ListTooDeep { index: 0 })
        );
        // The budget counts parameters inside lists: a list of MAX_PARAMS_IN_ALL entries is one
        // too many with the list itself.
        let fits = Param::List(vec![Param::Uint(0); MAX_PARAMS_IN_ALL - 1]);
        assert!(parse_params(&encode_params(&[fits])).is_ok());
        let over = Param::List(vec![Param::Uint(0); MAX_PARAMS_IN_ALL]);
        assert_eq!(
            parse_params(&encode_params(&[over])),
            Err(ParamsError::ListTooLong { index: 0 })
        );
        let spread = vec![Param::List(vec![Param::Uint(0); 100]); MAX_PARAMS];
        assert_eq!(
            parse_params(&encode_params(&spread)),
            Err(ParamsError::ListTooLong { index: 40 })
        );
        // A list cut short inside an entry.
        assert_eq!(
            parse_params(&[0x16, 0x02, 0x02, 0x00, 0x02, 0x06, 0x01]),
            Err(ParamsError::Truncated { index: 0 })
        );
    }

    #[test]
    fn hostile_blobs_are_refused_without_panicking() {
        // Kinds no parameter uses, negative kinds (odd first byte).
        for kind in [0x04u8, 0x14, 0x18, 0x01, 0x7f] {
            assert!(matches!(
                parse_params(&[kind, 0, 0, 0]),
                Err(ParamsError::UnknownKind { index: 0, .. })
            ));
        }
        // Cut short at every possible place: a cut between two parameters leaves the ones
        // before it, any other cut is a truncated parameter.
        let params = [
            Param::Int64(7),
            Param::Text(Bytes::from_static(b"xyz")),
            Param::Vec3f([0.0; 3]),
        ];
        let blob = encode_params(&params);
        let boundaries = [9, 14];
        for len in 1..blob.len() {
            let result = parse_params(&blob[..len]);
            match boundaries.iter().position(|&end| end == len) {
                Some(index) => assert_eq!(result.unwrap(), params[..=index], "{len}"),
                None => assert!(
                    matches!(result, Err(ParamsError::Truncated { .. })),
                    "{len}: {result:?}"
                ),
            }
        }
        // A text length beyond the blob, a varint that never ends.
        assert!(parse_params(&[0x08, 0xff, 0xff, 0x01, b'a']).is_err());
        assert!(
            parse_params(&[
                0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01
            ])
            .is_err()
        );
        // A list count the blob cannot hold is refused before allocating.
        assert!(matches!(
            parse_params(&[0x16, 0x02, 0xff, 0xff, 0xff, 0xff, 0x0f, 0, 0, 0]),
            Err(ParamsError::ListTooLong { index: 0 })
        ));
        // Too many parameters.
        let many = encode_params(&vec![Param::Uint(0); MAX_PARAMS + 1]);
        assert_eq!(parse_params(&many), Err(ParamsError::TooMany));
        let enough = encode_params(&vec![Param::Uint(0); MAX_PARAMS]);
        assert_eq!(parse_params(&enough).unwrap().len(), MAX_PARAMS);
    }

    #[test]
    fn movement_updates_read_in_the_official_layout() {
        let update = MovementUpdate {
            position: [61.5, 85.001, 64.5],
            velocity: [0.0, -9.8, 0.0],
            time: 110_000.125,
            interval: 0.205,
        };
        let blob = movement_update_params(&update);
        // Four parameters taking 40 bytes, as in S1 (section 3.1).
        assert_eq!(blob.len(), 40);
        let params = parse_params(&blob).unwrap();
        assert_eq!(movement_update(&params), Some(update));
        assert_eq!(movement_update(&params[..3]), None);
        assert_eq!(movement_update(&[Param::Int(1)]), None);
        // A kind-9 quaternion (SetRotationLocal) reads as one: first byte 0x12, 16 bytes.
        let quaternion = encode_params(&[Param::Quat([0.0, 0.707, 0.0, 0.707])]);
        assert_eq!((quaternion[0], quaternion.len()), (0x12, 17));
        assert_eq!(
            parse_params(&quaternion).unwrap(),
            [Param::Quat([0.0, 0.707, 0.0, 0.707])]
        );
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // A deterministic sweep over short blobs and a pseudo-random long one.
        for a in 0..=255u8 {
            for b in [0u8, 1, 2, 0x16, 0x7f, 0x80, 0xff] {
                let _ = parse_params(&[a, b]);
                let _ = parse_params(&[a, b, a, b, 0x80]);
            }
        }
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        for start in 0..64 {
            let _ = parse_params(&noise[start..]);
        }
    }
}
