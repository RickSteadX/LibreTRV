//! The stage-by-stage trace of a login: which messages went out and came in, on which connection,
//! when, and how long each stage took.
//!
//! Records hold type ids, names, lengths and frame kinds only, never message contents, so a trace
//! can be printed or stored without leaking the ticket or a session token.

use serde::{Serialize, Serializer};

/// One of the three connections of a session (docs/research/p1-message-layer.md section 2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Conn {
    /// The auth server connection, which also carries the lobby stage.
    As,
    /// The world connection.
    World,
    /// The post-login map-data connection to the world server.
    #[serde(rename = "mapdata")]
    MapData,
}

impl Conn {
    /// Short lowercase name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::As => "as",
            Self::World => "world",
            Self::MapData => "mapdata",
        }
    }
}

impl std::fmt::Display for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Login stages, in order. [`Stage::InGame`] follows the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// TCP connect to the auth server (through the guard).
    AsConnect,
    /// `AUTH_HANDSHAKE` until an accepting `AUTH_HANDSHAKE_ACK`.
    AsHandshake,
    /// `AUTH_LOGIN` until a world assignment arrives in `NET_NM` (with `AUTH_RESP1`,
    /// `AUTH_RESP2` and the session-data follow-up on the way).
    AsLogin,
    /// TCP connect to the assigned world address (through the guard).
    WorldConnect,
    /// `WORLD_HANDSHAKE` until `WORLD_HANDSHAKE_DONE` went out.
    WorldHandshake,
    /// `WORLD_PRE_CHALLENGE`, the empty reply and `WORLD_LOGIN`, until `WORLD_LOGIN_FINISHED`.
    WorldLogin,
    /// The map-data connection: `WORLD_POST_LOGIN_ACK` until `WORLD_POST_LOGIN_ACK_ACK`.
    MapData,
    /// The channel joins, then `WORLD_DATA` or `WORLD_MAP_DATA`, until `WORLD_READY` went out.
    JoinWorld,
    /// Until `WORLD_LOCAL_PLAYER_LOADED` names the player's own entity.
    LoadPlayer,
    /// Logged in; events flow.
    InGame,
}

impl Stage {
    /// The login stages in order (everything before [`Stage::InGame`]).
    pub const LOGIN: [Self; 9] = [
        Self::AsConnect,
        Self::AsHandshake,
        Self::AsLogin,
        Self::WorldConnect,
        Self::WorldHandshake,
        Self::WorldLogin,
        Self::MapData,
        Self::JoinWorld,
        Self::LoadPlayer,
    ];

    /// Snake-case name, as in JSON output.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::AsConnect => "as_connect",
            Self::AsHandshake => "as_handshake",
            Self::AsLogin => "as_login",
            Self::WorldConnect => "world_connect",
            Self::WorldHandshake => "world_handshake",
            Self::WorldLogin => "world_login",
            Self::MapData => "map_data",
            Self::JoinWorld => "join_world",
            Self::LoadPlayer => "load_player",
            Self::InGame => "in_game",
        }
    }

    /// Position in [`Stage::LOGIN`]; [`Stage::InGame`] is 9.
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }

    /// The stage after this one ([`Stage::InGame`] stays).
    #[must_use]
    pub fn next(self) -> Self {
        Self::LOGIN
            .get(self.index() + 1)
            .copied()
            .unwrap_or(Self::InGame)
    }
}

impl std::fmt::Display for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// How a message or frame travelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameKind {
    /// One flag-0 frame.
    Plain,
    /// One flag-1 (compressed) frame.
    Deflated,
    /// A 16-byte empty flag-0 lead frame, then a flag-1 frame (P1's login pair).
    LoginPair,
    /// A 16-byte empty flag-1 lead frame, then a flag-0 frame (P1's raw pair).
    RawPair,
    /// A 16-byte frame holding only padding, no message.
    Empty,
}

/// One message (or empty frame) in a stage record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageRecord {
    /// The connection.
    pub conn: Conn,
    /// Milliseconds since the session started.
    pub at_ms: u64,
    /// The type id; `None` for an empty frame.
    #[serde(serialize_with = "hex_id")]
    pub type_id: Option<u32>,
    /// The schema name; `None` for an unknown type and for an empty frame.
    pub name: Option<&'static str>,
    /// Message length in bytes (header included); 0 for an empty frame.
    pub len: usize,
    /// How it travelled.
    pub frame: FrameKind,
}

fn hex_id<S: Serializer>(id: &Option<u32>, s: S) -> Result<S::Ok, S::Error> {
    match id {
        Some(id) => s.serialize_str(&format!("0x{id:08X}")),
        None => s.serialize_none(),
    }
}

impl MessageRecord {
    /// The name, or the hex type id for an unknown type.
    #[must_use]
    pub fn label(&self) -> String {
        match (self.name, self.type_id) {
            (Some(name), _) => name.to_owned(),
            (None, Some(id)) => format!("0x{id:08X}"),
            (None, None) => "<empty frame>".to_owned(),
        }
    }
}

/// What happened in one stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageRecord {
    /// The stage.
    pub stage: Stage,
    /// When the stage began, in milliseconds since the session started.
    pub started_ms: Option<u64>,
    /// When it was reached (or failed).
    pub finished_ms: Option<u64>,
    /// Messages and frames sent during the stage.
    pub sent: Vec<MessageRecord>,
    /// Messages received during the stage.
    pub received: Vec<MessageRecord>,
    /// Records left out because the stage hit its record limit.
    pub omitted: u64,
    /// Observations: deviations from P1's expectations, skipped steps, dropped messages.
    pub notes: Vec<String>,
    /// The error that ended the stage, if one did.
    pub error: Option<String>,
}

impl StageRecord {
    pub(crate) fn new(stage: Stage) -> Self {
        Self {
            stage,
            started_ms: None,
            finished_ms: None,
            sent: Vec::new(),
            received: Vec::new(),
            omitted: 0,
            notes: Vec::new(),
            error: None,
        }
    }

    /// How long the stage took, once finished.
    #[must_use]
    pub fn duration_ms(&self) -> Option<u64> {
        Some(self.finished_ms?.saturating_sub(self.started_ms?))
    }

    /// Whether the stage was reached without error.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.finished_ms.is_some() && self.error.is_none()
    }

    /// Labels of the sent records, in order (for assertions).
    #[must_use]
    pub fn sent_labels(&self) -> Vec<String> {
        self.sent.iter().map(MessageRecord::label).collect()
    }

    /// Labels of the received records, in order (for assertions).
    #[must_use]
    pub fn received_labels(&self) -> Vec<String> {
        self.received.iter().map(MessageRecord::label).collect()
    }
}

/// The records of every login stage, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trace {
    /// One record per login stage, in [`Stage::LOGIN`] order.
    pub stages: Vec<StageRecord>,
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            stages: Stage::LOGIN.iter().map(|&s| StageRecord::new(s)).collect(),
        }
    }
}

impl Trace {
    /// The record of `stage` ([`Stage::InGame`] has none).
    #[must_use]
    pub fn stage(&self, stage: Stage) -> Option<&StageRecord> {
        self.stages.get(stage.index())
    }

    pub(crate) fn stage_mut(&mut self, stage: Stage) -> Option<&mut StageRecord> {
        self.stages.get_mut(stage.index())
    }

    /// Stages that started, in order.
    pub fn started(&self) -> impl Iterator<Item = &StageRecord> {
        self.stages.iter().filter(|r| r.started_ms.is_some())
    }

    /// Every note of every stage, with its stage.
    pub fn notes(&self) -> impl Iterator<Item = (Stage, &str)> {
        self.stages
            .iter()
            .flat_map(|r| r.notes.iter().map(move |n| (r.stage, n.as_str())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_order_and_names() {
        assert_eq!(Stage::LOGIN.len(), 9);
        for (i, stage) in Stage::LOGIN.iter().enumerate() {
            assert_eq!(stage.index(), i);
        }
        assert_eq!(Stage::AsConnect.next(), Stage::AsHandshake);
        assert_eq!(Stage::LoadPlayer.next(), Stage::InGame);
        assert_eq!(Stage::InGame.next(), Stage::InGame);
        assert_eq!(Stage::InGame.index(), 9);
        assert_eq!(Stage::MapData.to_string(), "map_data");
    }

    #[test]
    fn records_serialize_without_contents() {
        let record = MessageRecord {
            conn: Conn::MapData,
            at_ms: 5,
            type_id: Some(0x05DC_5CBF),
            name: Some("WORLD_POST_LOGIN_ACK"),
            len: 18,
            frame: FrameKind::Plain,
        };
        let json = serde_json::to_string(&record).expect("json");
        assert_eq!(
            json,
            r#"{"conn":"mapdata","at_ms":5,"type_id":"0x05DC5CBF","name":"WORLD_POST_LOGIN_ACK","len":18,"frame":"plain"}"#
        );
        let empty = MessageRecord {
            type_id: None,
            name: None,
            len: 0,
            frame: FrameKind::Empty,
            ..record
        };
        assert_eq!(empty.label(), "<empty frame>");
        let mut stage = StageRecord::new(Stage::WorldLogin);
        stage.started_ms = Some(3);
        stage.finished_ms = Some(10);
        assert_eq!(stage.duration_ms(), Some(7));
        assert!(stage.is_done());
    }
}
