//! Typed events delivered while in game.

use serde::{Serialize, Serializer};

use crate::choices::Vec3;
use crate::trace::Conn;

fn hex_id<S: Serializer>(id: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("0x{id:08X}"))
}

/// Something the server sent, read as far as the client understands it.
///
/// Entity events carry `is_self`, true when the entity is the player's own (from
/// `WORLD_LOCAL_PLAYER_LOADED`), so that "another player arrived or moved" is `!is_self`. The
/// layouts are those of the S1 capture; see [`crate::choices`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Event {
    /// `WORLD_SPAWN_ENTITY`: a non-player entity came into view.
    EntitySpawned {
        /// The entity, when it could be read.
        entity_id: Option<u64>,
        /// The asset path (field 2), cut to 128 characters.
        asset_path: Option<String>,
        /// The position of the transform in its entity blob, when it could be read.
        position: Option<Vec3>,
        /// Whether this is the player's own entity.
        is_self: bool,
    },
    /// `WORLD_ENTITY_POSITION`: a non-player entity left this client's view (INFERRED meaning).
    EntityLeft {
        /// The entity.
        entity_id: u64,
        /// The 16-block cell it was in.
        cell: [i32; 3],
        /// Whether this is the player's own entity.
        is_self: bool,
    },
    /// `WORLD_PLAYER_FULL_DATA`: another player arrived.
    PlayerArrived {
        /// The player's entity.
        entity_id: u64,
        /// Where it is, when its entity could be read.
        position: Option<Vec3>,
        /// Whether this is the player's own entity.
        is_self: bool,
    },
    /// `WORLD_PLAYER_REMOVED`: a player left.
    PlayerLeft {
        /// The player's entity.
        entity_id: u64,
        /// Whether this is the player's own entity.
        is_self: bool,
    },
    /// `WORLD_ENTITY_UPDATE` with a transform component: an entity moved or turned.
    EntityMoved {
        /// The entity.
        entity_id: u64,
        /// Where it is, when the update says.
        position: Option<Vec3>,
        /// Its velocity in blocks per second, when the update says.
        velocity: Option<Vec3>,
        /// Its rotation, a unit quaternion in wire order, when the update says.
        rotation: Option<[f32; 4]>,
        /// Whether this is the player's own entity.
        is_self: bool,
    },
    /// A player's class: `OnClassChangeComplete` for the player's own switch, with the class of
    /// the `PlayInitSound` before it, or an entity update whose class component names another
    /// player's active class ([`crate::choices::update_active_class`]).
    ClassChanged {
        /// The player whose class it is.
        entity_id: u64,
        /// The class number, as the client sends it in `SetClass`, when the server named it.
        class: Option<i64>,
        /// Whether this is the player's own entity.
        is_self: bool,
    },
    /// Any other `WORLD_NET_EVENT`.
    NetEvent {
        /// The actor.
        entity_id: Option<u64>,
        /// The event name, cut to 128 characters.
        name: Option<String>,
        /// Length of the parameter blob.
        params_len: usize,
    },
    /// `NET_KEEPALIVE`.
    Keepalive {
        /// The connection it came on (the AS, on the official server).
        conn: Conn,
        /// Whether the client answered it with its clock ping (on the AS only).
        answered: bool,
    },
    /// `AUTH_PING` from the server: its answer to the client's clock ping.
    PingAnswered {
        /// The clock the answer carries, in seconds.
        clock: Option<f64>,
    },
    /// `MAPDATA_PING`, the map-data ping.
    MapDataPing {
        /// Whether the client echoed it.
        answered: bool,
    },
    /// A later `NM_WORLD_INFO` named a different world address. The client does not follow it.
    WorldReassigned {
        /// The new address.
        address: String,
    },
    /// A known message type the client does not interpret further.
    Message {
        /// The connection.
        conn: Conn,
        /// The type id.
        #[serde(serialize_with = "hex_id")]
        type_id: u32,
        /// The schema name.
        name: &'static str,
        /// Message length in bytes, header included.
        len: usize,
    },
    /// A message type the schema set does not know.
    Unknown {
        /// The connection.
        conn: Conn,
        /// The type id.
        #[serde(serialize_with = "hex_id")]
        type_id: u32,
        /// Message length in bytes, header included.
        len: usize,
    },
    /// A connection ended.
    Disconnected {
        /// The connection.
        conn: Conn,
        /// Why: closed by the server, an i/o error or a frame error.
        reason: String,
        /// Whether the session is over (the AS or world connection ended). The map-data
        /// connection may end on its own after the map data (INFERRED, msg §4.3).
        session_ended: bool,
    },
    /// Events were dropped because the caller did not take them fast enough.
    EventsDropped {
        /// How many since the last report.
        count: u64,
    },
}

impl Event {
    /// The entity an entity event is about.
    #[must_use]
    pub fn entity_id(&self) -> Option<u64> {
        match self {
            Self::EntitySpawned { entity_id, .. } | Self::NetEvent { entity_id, .. } => *entity_id,
            Self::EntityLeft { entity_id, .. }
            | Self::PlayerArrived { entity_id, .. }
            | Self::PlayerLeft { entity_id, .. }
            | Self::EntityMoved { entity_id, .. }
            | Self::ClassChanged { entity_id, .. } => Some(*entity_id),
            _ => None,
        }
    }

    /// Whether this is an entity event about someone other than the player.
    #[must_use]
    pub fn is_other_entity(&self) -> bool {
        match self {
            Self::EntitySpawned { is_self, .. }
            | Self::EntityLeft { is_self, .. }
            | Self::PlayerArrived { is_self, .. }
            | Self::PlayerLeft { is_self, .. }
            | Self::EntityMoved { is_self, .. }
            | Self::ClassChanged { is_self, .. } => !is_self,
            _ => false,
        }
    }

    /// Fills `is_self` from the player's own entity id, known by the time the event is handed
    /// out (an entity can spawn before `WORLD_LOCAL_PLAYER_LOADED` arrives).
    pub(crate) fn with_self(mut self, own: Option<u64>) -> Self {
        match &mut self {
            Self::EntitySpawned {
                entity_id, is_self, ..
            } => *is_self = own.is_some() && *entity_id == own,
            Self::EntityLeft {
                entity_id, is_self, ..
            }
            | Self::PlayerArrived {
                entity_id, is_self, ..
            }
            | Self::PlayerLeft { entity_id, is_self }
            | Self::EntityMoved {
                entity_id, is_self, ..
            }
            | Self::ClassChanged {
                entity_id, is_self, ..
            } => *is_self = own == Some(*entity_id),
            _ => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape() {
        let event = Event::Unknown {
            conn: Conn::World,
            type_id: 0x0123_4567,
            len: 9,
        };
        assert_eq!(
            serde_json::to_string(&event).expect("json"),
            r#"{"event":"unknown","conn":"world","type_id":"0x01234567","len":9}"#
        );
        let moved = Event::EntityMoved {
            entity_id: 7,
            position: Some(Vec3::new(1.0, 2.0, 3.0)),
            velocity: None,
            rotation: Some([0.0, 0.0, 0.0, 1.0]),
            is_self: false,
        };
        assert!(moved.is_other_entity());
        let mine = moved.with_self(Some(7));
        assert!(!mine.is_other_entity());
        assert_eq!(mine.entity_id(), Some(7));
        let class = Event::ClassChanged {
            entity_id: 8,
            class: Some(11),
            is_self: false,
        };
        assert_eq!(
            serde_json::to_string(&class).expect("json"),
            r#"{"event":"class_changed","entity_id":8,"class":11,"is_self":false}"#
        );
        assert!(class.clone().with_self(Some(7)).is_other_entity());
        assert!(!class.with_self(Some(8)).is_other_entity());
        let arrived = Event::PlayerArrived {
            entity_id: 9,
            position: None,
            is_self: false,
        };
        assert_eq!(
            serde_json::to_string(&arrived).expect("json"),
            r#"{"event":"player_arrived","entity_id":9,"position":null,"is_self":false}"#
        );
        assert!(
            Event::PlayerLeft {
                entity_id: 9,
                is_self: false
            }
            .is_other_entity()
        );
        assert!(!Event::MapDataPing { answered: true }.is_other_entity());
    }
}
