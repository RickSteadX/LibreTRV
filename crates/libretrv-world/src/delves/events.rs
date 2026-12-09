//! `DelveEvent`: the delve's own wire items, pushed as `WorldEvent::Delve` (D0b; plan §1.1).
//!
//! Delve logic pushes its items into the world's one ordered output, as
//! [`crate::WorldEvent::Delve`], and where an existing [`crate::WorldEvent`] already says a thing
//! (a hit, a death, a teleport, a spawn of a mob, a map change) it pushes that one. Every event
//! names its recipient. trvd's world host encodes each group in its own file
//! (`world/host/delves`, `protocol/delves/*`), in the order the world pushed them.
//!
//! A component a unit changes or spawns is a [`Part`] of its group, each group's type its owner's
//! (empty until the owner fills it): a unit adds its variants and their encoders in its own files.

use libretrv_store::WorldId;

use super::service::ServiceDelta;
use super::types::SpawnRecord;
use crate::events::EntityId;

/// A delve's wire item (plan D0b).
#[derive(Debug, Clone, PartialEq)]
pub enum DelveEvent {
    /// A delta of the delve_service 0x3AC (`protocol::delves::service`), to every player of the
    /// world.
    Service(ServiceDelta),
    /// The world's `WORLD_004DBA16` in its blob form anew, its zone level and respawn point
    /// changed (D4 at a tier start; `protocol::delves::station`).
    Blob {
        /// WORLD_DATA f14, the zone level.
        level: i32,
        /// f15, the respawn point.
        spawn: [i32; 3],
        /// f9 f0, the world clock in seconds (D3b: the postpath's is the new 0x3AC f14 − 180).
        clock: f64,
    },
    /// An entity shown (`protocol::delves::forms`), in its record's form.
    Spawn {
        /// Its id.
        entity: EntityId,
        /// What it is.
        record: SpawnRecord,
        /// A predicted spawn's shooter and key, `WORLD_SPAWN_ENTITY` f6 and f7 (gap-1-2 §4).
        shooter: Option<(EntityId, i64)>,
    },
    /// A device's components changed: `WORLD_ENTITY_UPDATE` of its parts.
    DeviceUpdate {
        /// The device.
        entity: EntityId,
        /// What changed, in wire order.
        parts: Vec<Part>,
    },
    /// The recipient's own entity's components changed: an own update.
    OwnUpdate {
        /// The recipient's player entity.
        player: EntityId,
        /// What changed, in wire order.
        parts: Vec<Part>,
    },
    /// A notice of an install key and its arguments, as chat `#INFO`.
    Info {
        /// The key.
        key: String,
        /// Its arguments.
        args: Vec<String>,
    },
    /// `WORLD_LOC_NOTIFICATION {1: key, 3: f0, 4: args}`.
    Loc {
        /// The key.
        key: String,
        /// Field 3 (-65536 a system line's).
        f0: i32,
        /// Its arguments.
        args: Vec<String>,
    },
    /// A net event on `entity`, its group's.
    Net {
        /// The entity it is on.
        entity: EntityId,
        /// The event.
        part: Part,
    },
    /// `WORLD_TRANSFER` of the recipient: to `to`, or back to its delve's hub with `None`.
    Transfer {
        /// The world.
        to: Option<WorldId>,
    },
    /// `SetRotationLocal` of `entity` (gap-2-9 §5.2), just before its woken send in the column
    /// view's frame (D9; `protocol::delves::view`).
    Turn {
        /// The entity, a mob or a device.
        entity: EntityId,
        /// Its yaw in radians (a mob's birth yaw, a device's degrees turned): the spawn's 0x2E f6.
        yaw: f32,
    },
}

/// A component (or a net event) of a delve's group (plan §1.8): each encoded by its group's file
/// of `protocol::delves`.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// D0b's: the forms' common components.
    Common(CommonPart),
    /// D3a's: 0x3BC, 0x3C0, the 0x2C beam.
    Path(super::path::PathPart),
    /// D3b's: 0xC0, 0xEE, 0x166, 0x2CE, the svc 6 0xC6.
    Lair(super::lair::LairPart),
    /// D4's: 0x3BE, the portalservice 0xAC, the own 0x37C.
    Station(super::station::StationPart),
    /// D5b's: 0x12C, 0x3CA, 0x3D8.
    Mods(super::mods::ModsPart),
    /// D6a's: the chests' and drops' components.
    Loot(super::chests::LootPart),
    /// D6c's: 0x272, 0x2D4, the 0x148 delve values.
    Records(super::records::RecordsPart),
}

/// The components the forms share (D0b; gap-1-2 §5, §11).
#[derive(Debug, Clone, PartialEq)]
pub enum CommonPart {
    /// 0x00 {f0 `path`, f2 2}: a full form's first component (the controller's path empty).
    Entity {
        /// f0.
        path: String,
    },
    /// 0x2E: f0 the position, f6 the turn by `yaw` degrees when given.
    Transform {
        /// Where.
        at: [f32; 3],
        /// The yaw in degrees.
        yaw: Option<f32>,
    },
    /// 0x02 f22: the health.
    Health(f64),
    /// 0x02 f24 1: dead.
    Dead,
    /// 0xD4 f1: the tags.
    Tags(Vec<String>),
    /// 0x0C: the fields given, each an id but f1.
    Team {
        /// f0, the owner.
        owner: Option<EntityId>,
        /// f1, the team (1 a player's, 2 the mobs').
        team: Option<i64>,
        /// f2, the spawner.
        spawner: Option<EntityId>,
        /// f3, the quest (a boss's controller).
        quest: Option<EntityId>,
    },
}
