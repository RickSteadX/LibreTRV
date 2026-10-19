//! What the server sends while a player enters a world, behind one trait.
//!
//! P1 shows only that these messages arrive and what they trigger, not their content
//! (docs/research/p1-message-layer.md sections 3.2, 3.3 and 5): `WORLD_MAP_DATA` on the
//! map-data connection makes the client send `WORLD_READY`; `WORLD_DATA` after the channel join
//! starts its loading; `WORLD_LOCAL_PLAYER_LOADED` names its own entity, and P1 drops it unless
//! a `WORLD_DATA` came first; `WORLD_PLAYER_FULL_DATA` carries the joining player's serialized
//! state. [`MinimalEntryContent`] sends the least the schema allows. Content taken from a real
//! capture (spike S4) plugs in as another [`WorldEntryContent`] through
//! [`crate::ServerBuilder::entry_content`], without touching the connection code.

use trove_codec::RawMessage;
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::typed::Message;
use trove_store::WorldKind;

use crate::protocol;

/// Everything troved knows about a player entering a world, for building entry messages.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EntryContext {
    /// The world's local id.
    pub world_id: i64,
    /// The world's name.
    pub world_name: String,
    /// What the world is for.
    pub world_kind: WorldKind,
    /// The player's local account id.
    pub account_id: i64,
    /// The entity id troved gave the player in this world.
    pub entity_id: u64,
    /// The channel number of the world assignment (`$Channel_World#<n>`).
    pub channel_id: u64,
    /// Where the player appears, in block coordinates.
    pub spawn_point: [i32; 3],
}

/// The messages of a world entry. Each method returns messages sent in order, one per frame.
pub trait WorldEntryContent: Send + Sync + 'static {
    /// Sent on the map-data connection right after `WORLD_POST_LOGIN_ACK_ACK`. Must contain
    /// what makes the client send `WORLD_READY` (P1: `WORLD_MAP_DATA`).
    fn map_data(&self, entry: &EntryContext) -> Vec<RawMessage>;

    /// Sent on the world connection once the client joined the channel
    /// (`WORLD_CHANNEL_JOIN`), or at `WORLD_READY` if no join came first. Must contain
    /// `WORLD_DATA` (P1 needs it before `WORLD_LOCAL_PLAYER_LOADED`).
    fn world_data(&self, entry: &EntryContext) -> Vec<RawMessage>;

    /// Sent on the world connection after `WORLD_READY`, before the other players are spawned.
    /// Must contain `WORLD_LOCAL_PLAYER_LOADED` with the entry's entity id.
    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage>;
}

/// The least the schema allows: empty `WORLD_MAP_DATA` and `WORLD_DATA` (both `fields: []` in
/// the schema) and `WORLD_LOCAL_PLAYER_LOADED` with the entity id.
///
/// `WORLD_PLAYER_FULL_DATA` is left out: its one known field is a zlib-wrapped serializer blob
/// whose content nobody has decoded yet (S7a item 12), and a made-up blob could break a real
/// client where a missing message only leaves something unloaded. A capture-based
/// [`WorldEntryContent`] adds it.
#[derive(Debug, Clone, Copy, Default)]
pub struct MinimalEntryContent;

impl WorldEntryContent for MinimalEntryContent {
    fn map_data(&self, _entry: &EntryContext) -> Vec<RawMessage> {
        vec![RawMessage::empty(wire::WorldMapData::TYPE_ID)]
    }

    fn world_data(&self, _entry: &EntryContext) -> Vec<RawMessage> {
        vec![RawMessage::empty(wire::WorldData::TYPE_ID)]
    }

    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage> {
        vec![protocol::local_player_loaded(entry.entity_id)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_content_has_the_messages_p1_waits_for() {
        let entry = EntryContext {
            world_id: 1,
            world_name: "hub".to_owned(),
            world_kind: WorldKind::Hub,
            account_id: 3,
            entity_id: 77,
            channel_id: 1,
            spawn_point: [0, 32, 0],
        };
        let content = MinimalEntryContent;
        let ids = |messages: Vec<RawMessage>| -> Vec<u32> {
            messages
                .into_iter()
                .map(|message| message.type_id)
                .collect()
        };
        assert_eq!(ids(content.map_data(&entry)), [wire::WorldMapData::TYPE_ID]);
        assert_eq!(ids(content.world_data(&entry)), [wire::WorldData::TYPE_ID]);
        let loaded = content.player_loaded(&entry);
        assert_eq!(protocol::parse_local_player_loaded(&loaded[0]), Some(77));
    }
}
