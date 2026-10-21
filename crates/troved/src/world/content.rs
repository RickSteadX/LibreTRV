//! What the server sends while a player enters a world, behind one trait.
//!
//! P1 shows only that these messages arrive and what they trigger, not their content
//! (docs/research/p1-message-layer.md sections 3.2, 3.3 and 5): `WORLD_MAP_DATA` on the
//! map-data connection makes the client send `WORLD_READY`; `WORLD_DATA` after the channel join
//! starts its loading; `WORLD_LOCAL_PLAYER_LOADED` names its own entity, and P1 drops it unless
//! a `WORLD_DATA` came first; `WORLD_PLAYER_FULL_DATA` carries the joining player's serialized
//! state. [`MinimalEntryContent`] sends the least the schema allows, and stays the default.
//!
//! S1 showed far more (docs/research/s2b-s7a-login-anatomy.md sections 4 and 5): a world object in
//! `WORLD_DATA`, a burst of about 350 spawns, 26 to 28 world services, 64 map columns, and the
//! own entity of about 500 KB in `WORLD_LOCAL_PLAYER_LOADED` field 2. [`CapturedEntryContent`]
//! replays such an entry from a file `trovecap world-entry` cut out of a redacted capture, with
//! troved's own values put in (spike S4's second try, docs/runbooks/S4-real-client.md). Either
//! plugs in through [`crate::ServerBuilder::entry_content`], without touching the connection
//! code.
//!
//! [`SpawnTemplates`], from a file `trovecap spawn-templates` wrote, holds the mob births an
//! admin's `!spawn` copies (through [`crate::ServerBuilder::spawn_templates`]).

mod captured;
pub(crate) mod spawns;

use std::fmt;

use trove_codec::RawMessage;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_store::{WorldKind, mask_glyph_id};

pub use self::captured::{CapturedEntryContent, CapturedError, CapturedSummary};
pub use self::spawns::{SpawnTemplates, SpawnTemplatesError, SpawnTemplatesSummary};
use crate::protocol;

/// Everything troved knows about a player entering a world, for building entry messages.
/// `Debug` masks the Glyph account id.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EntryContext {
    /// The world's local id.
    pub world_id: i64,
    /// The world's id on the wire ([`protocol::wire_world_id`]): `NM_WORLD_INFO` field 2, the
    /// world's chat channels and the client's `WORLD_CHANNEL_JOIN`.
    pub wire_world_id: i64,
    /// The world's name.
    pub world_name: String,
    /// What the world is for.
    pub world_kind: WorldKind,
    /// The player's local account id.
    pub account_id: i64,
    /// The player's Glyph account id, as its world login named it. The official server sends it
    /// back to the player in `WORLD_PERMISSION_STATE` (S1); it is never logged unmasked.
    pub glyph_account_id: u64,
    /// The entity id troved gave the player in this world.
    pub entity_id: u64,
    /// Where the player appears, in block coordinates.
    pub spawn_point: [i32; 3],
}

impl fmt::Debug for EntryContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryContext")
            .field("world_id", &self.world_id)
            .field("wire_world_id", &self.wire_world_id)
            .field("world_name", &self.world_name)
            .field("world_kind", &self.world_kind)
            .field("account_id", &self.account_id)
            .field(
                "glyph_account_id",
                &mask_glyph_id(&self.glyph_account_id.to_string()),
            )
            .field("entity_id", &self.entity_id)
            .field("spawn_point", &self.spawn_point)
            .finish()
    }
}

/// The messages of a world entry. Each method returns messages sent in order, one per frame.
pub trait WorldEntryContent: Send + Sync + 'static {
    /// Sent on the map-data connection after `WORLD_POST_LOGIN_ACK_ACK`, once the world
    /// connection has sent [`WorldEntryContent::world_data`] (and
    /// [`crate::protocol::MAP_DATA_AFTER_WORLD_DATA`] later), the order of S1. Must contain what
    /// makes the client send `WORLD_READY` (P1: `WORLD_MAP_DATA`).
    fn map_data(&self, entry: &EntryContext) -> Vec<RawMessage>;

    /// Sent on the world connection once the client joined the channel
    /// (`WORLD_CHANNEL_JOIN`), or at `WORLD_READY` if no join came first. Must contain
    /// `WORLD_DATA` (P1 needs it before `WORLD_LOCAL_PLAYER_LOADED`).
    fn world_data(&self, entry: &EntryContext) -> Vec<RawMessage>;

    /// Sent on the world connection after `WORLD_READY`, before the other players are spawned.
    /// Must contain `WORLD_LOCAL_PLAYER_LOADED` with the entry's entity id.
    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage>;

    /// The highest entity id the content gives entities of its own (0 for none). troved numbers
    /// its players above it, so that no player shares an id with such an entity.
    fn highest_entity_id(&self) -> u64 {
        0
    }

    /// The health the entry gives the player, when its own entity holds one: the player's maximum
    /// (OBSERVED: the official regeneration stops at the entry's value,
    /// docs/research/s8-mob-attacks.md section 5). `None` when the content gives none.
    fn player_health(&self) -> Option<f64> {
        None
    }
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
            wire_world_id: protocol::wire_world_id(1),
            world_name: "hub".to_owned(),
            world_kind: WorldKind::Hub,
            account_id: 3,
            glyph_account_id: 900_000_000_000_042,
            entity_id: 77,
            spawn_point: [0, 32, 0],
        };
        let content = MinimalEntryContent;
        assert_eq!(content.highest_entity_id(), 0);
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

    #[test]
    fn debug_masks_the_glyph_account_id() {
        let entry = EntryContext {
            world_id: 1,
            wire_world_id: protocol::wire_world_id(1),
            world_name: "hub".to_owned(),
            world_kind: WorldKind::Hub,
            account_id: 3,
            glyph_account_id: 900_000_000_000_042,
            entity_id: 77,
            spawn_point: [0, 32, 0],
        };
        let text = format!("{entry:?}");
        assert!(!text.contains("900000000000042"), "{text}");
        assert!(text.contains("entity_id: 77"), "{text}");
    }
}
