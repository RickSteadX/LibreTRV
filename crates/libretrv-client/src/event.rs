//! Typed events delivered while in game.

use std::fmt;

use bytes::Bytes;
use serde::{Serialize, Serializer};

use crate::choices::Vec3;
use crate::trace::{Conn, hex_id};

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
    /// `WORLD_MAP_DATA` on the map-data connection: a map column, 16 × 256 × 16 blocks with its
    /// minimum corner at `x`, `z` (docs/research/s9-map-columns.md). The entry's own columns come
    /// before the client is in game, so these are the ones streamed after it.
    MapColumn {
        /// Field 0, 0 when left out.
        x: i32,
        /// Field 1, 0 when left out.
        z: i32,
        /// Field 2, the zlib `kiwid` column as sent (`libretrv_content::kiwi` reads it).
        column: ColumnBlob,
        /// Whether field 3, the 16 chunks' overrides, came with it.
        overrides: bool,
        /// Whether field 4, the column's owner (an entity id, applied with field 5; FACT,
        /// docs/research/protocol-map/mining.md section 2.3), came and is not 0: the official hub
        /// entry's columns carry 1 (OBSERVED).
        entry: bool,
    },
    /// `MAPDATA_COLUMN_NOTICE {0: x, 1: z}`: the owner of the column at `x`, `z` changes, to field
    /// 2, 0 without it (FACT, the real client's handler, docs/research/protocol-map/world.md
    /// section 2.4); it unloads nothing.
    ColumnNotice {
        /// Field 0, 0 when left out.
        x: i32,
        /// Field 1, 0 when left out.
        z: i32,
    },
    /// `MAPDATA_BLOCK_CHANGE`: cells of one 16³ chunk changed.
    BlockChanged {
        /// The chunk's minimum corner, in blocks (fields 0 to 2).
        chunk: [i32; 3],
        /// The changed cells, in the order of the override lists.
        cells: Vec<CellChange>,
    },
    /// A later `NM_WORLD_INFO` named a different world address without a `WORLD_TRANSFER`
    /// before it. The client does not follow it.
    WorldReassigned {
        /// The new address.
        address: String,
    },
    /// `WORLD_TRANSFER` on the world connection: a world change begins, and the server closes
    /// this world's connections (docs/flows.md section 7).
    WorldTransfer {
        /// Field 3, the old world's kind (10 the hub, 12 an adventure world).
        from_kind: Option<u32>,
        /// Field 4, the new world's kind.
        to_kind: Option<u32>,
        /// Field 2: 1 into the geode hub (OBSERVED), else left out; INFERRED the atlas item's
        /// f28.
        hub: Option<i32>,
        /// Field 6, the new world's portal key.
        portal_key: String,
    },
    /// The new world's `NM_WORLD_INFO` after a `WORLD_TRANSFER`: the client is out of the game
    /// until the caller logs it in to the new world ([`crate::Session::login`]), with the
    /// session's token.
    WorldChanged {
        /// The new address.
        address: String,
        /// The new world's id.
        world_id: Option<i64>,
        /// The new world's kind.
        world_kind: Option<u32>,
        /// The new world's field 6, INFERRED its zone level.
        zone_level: Option<i32>,
    },
    /// `0x0726950E` refusing the name typed at the name prompt: the client types its next name.
    NameRefused {
        /// The result's code.
        code: i64,
    },
    /// `0x0726950E {}`: the server took the name typed at the name prompt.
    NameAccepted,
    /// `NM_WORLD_INFO {0: code}`: the server refused a world change; the client stays where it
    /// is.
    WorldChangeRefused {
        /// The refusal's code (5 `$WorldNotFound`, 9 `$WorldAccessDenied_RequirementsNotMet`).
        code: i32,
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

/// The bytes of a map column as the server sent them. `Debug` and JSON show their length only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ColumnBlob(Bytes);

impl ColumnBlob {
    /// The bytes.
    pub(crate) fn new(bytes: Bytes) -> Self {
        Self(bytes)
    }

    /// The bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Their number.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ColumnBlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ColumnBlob(<{} bytes>)", self.0.len())
    }
}

impl Serialize for ColumnBlob {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(self.0.len() as u64)
    }
}

/// One entry of a `MAPDATA_CHUNK_OVERRIDES`: list 0 to 3 at the same position, reported as sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CellChange {
    /// List 0: the cell's index in the chunk, `y·256 + z·16 + x`.
    pub cell: u32,
    /// List 1: the kind (INFERRED).
    pub kind: u32,
    /// List 2: the whole data word (FACT for 103-457, docs/research/protocol-map/world.md section
    /// 2.2; the name is older).
    pub data_high: u32,
    /// List 3: the light (INFERRED, docs/research/s9-map-columns.md section 6).
    pub light: u32,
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
        let column = Event::MapColumn {
            x: -16,
            z: 32,
            column: ColumnBlob::new(Bytes::from_static(b"\x78\x9c\x00\x00\xff\xff")),
            overrides: false,
            entry: false,
        };
        assert_eq!(
            serde_json::to_string(&column).expect("json"),
            r#"{"event":"map_column","x":-16,"z":32,"column":6,"overrides":false,"entry":false}"#
        );
        assert!(format!("{column:?}").contains("ColumnBlob(<6 bytes>)"));
        assert_eq!(column.entity_id(), None);
        let change = Event::BlockChanged {
            chunk: [16, 80, 112],
            cells: vec![CellChange {
                cell: 1878,
                kind: 1,
                data_high: 1,
                light: 0,
            }],
        };
        assert_eq!(
            serde_json::to_string(&change).expect("json"),
            r#"{"event":"block_changed","chunk":[16,80,112],"cells":[{"cell":1878,"kind":1,"data_high":1,"light":0}]}"#
        );
    }
}
