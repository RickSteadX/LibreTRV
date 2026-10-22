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
//!
//! [`ProductBooks`], from a file `trovecap product-books` wrote, holds the store's class page
//! (`crate::world::shop`, through [`crate::ServerBuilder::product_books`]); [`ClassTemplates`],
//! from a file `trovecap class-templates` wrote, the ability bar a class switch sends (through
//! [`crate::ServerBuilder::class_templates`]).
//!
//! The generic profile of docs/showcase.md (step P3) splits the captured entry in two:
//! `trovecap profile-template` writes the shared hub entry without the own entity (format
//! `troveps-world-entry/2`, read by [`CapturedEntryContent`]) and a scrubbed own entity
//! ([`ProfileTemplate`]). [`AssembledEntryContent`] puts them together: every player gets the
//! shared entry and an own entity rendered for it ([`ProfileTemplate::render_own`]) with its
//! entity id, name, class, position and fresh ids for the abilities its ability bar embeds.
//!
//! The other players see a player through [`OtherView`] (docs/showcase.md, step P4): the same
//! template in the form strangers' entities had in the captures, with the private components cut
//! to the stubs `trovecap entity-census` found ([`ComponentStubs`]), and the player's name, class,
//! position, facing, health and ability ids written in.
//!
//! What the other players get of a player, and of its class switches, is the content's to say
//! ([`WorldEntryContent::others_entity`], [`WorldEntryContent::class_change_components`]): the
//! generic profile's [`OtherView`] ([`AssembledEntryContent`]) or a built player's own entity
//! without what only its owner gets ([`BuiltEntryContent`]). The players of content that says
//! nothing are shown as troved's minimal entity.

mod assembled;
mod built;
mod captured;
pub(crate) mod class_templates;
mod others;
pub(crate) mod products;
mod profile;
pub(crate) mod spawns;

use std::fmt;

use trove_codec::RawMessage;
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_store::{WorldKind, mask_glyph_id};

pub use self::assembled::{AssembledEntryContent, AssembledError};
pub use self::built::{
    BaseStats, BuiltEntryContent, BuiltEntryError, ClassBody, OWN_COMPONENTS, PlayerBuilder,
    PlayerBuilderError, START_LEVEL, STAT_COUNT,
};
pub use self::captured::{CapturedEntryContent, CapturedError, CapturedSummary};
pub(crate) use self::captured::{decode_base64, json_problem, parse_line};
pub use self::class_templates::{
    ClassTemplate, ClassTemplates, ClassTemplatesError, ClassTemplatesSummary,
};
pub use self::others::{
    ComponentStubs, ComponentStubsError, ComponentStubsSummary, OtherView, OtherViewError,
    OtherViewSummary, STRANGER_FIELDS, STUBS_FORMAT,
};
pub use self::products::{
    PAYMENT_METHODS, ProductBooks, ProductBooksError, ProductBooksSummary, empty_book,
    purchase_granted,
};
pub use self::profile::{
    OwnIds, PlayerProfile, ProfileTemplate, ProfileTemplateError, ProfileTemplateSummary,
};
pub use self::spawns::{SpawnTemplates, SpawnTemplatesError, SpawnTemplatesSummary};
use crate::protocol;

/// Everything troved knows about a player entering a world, for building entry messages.
/// `Debug` masks the Glyph account id and leaves the player's name out.
#[derive(Clone, PartialEq)]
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
    /// The player as its own entity shows it (name, class, position), once it is in its world:
    /// troved fills it in at `WORLD_READY`, before [`WorldEntryContent::player_loaded`]; `None`
    /// before.
    pub profile: Option<PlayerProfile>,
    /// Fresh entity ids for the entities the own entity embeds (the abilities of its ability
    /// bar), [`WorldEntryContent::embedded_entities`] of them, from troved's entity counter;
    /// filled in with [`EntryContext::profile`].
    pub embedded_ids: Vec<u64>,
}

impl EntryContext {
    /// A context for an entry into world `world_id` (named `world_name`, of kind `world_kind`)
    /// of the player of local account `account_id` and Glyph account `glyph_account_id`, with
    /// entity id `entity_id`, appearing at `spawn_point`; no profile yet.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        world_id: i64,
        world_name: impl Into<String>,
        world_kind: WorldKind,
        account_id: i64,
        glyph_account_id: u64,
        entity_id: u64,
        spawn_point: [i32; 3],
    ) -> Self {
        Self {
            world_id,
            wire_world_id: protocol::wire_world_id(world_id),
            world_name: world_name.into(),
            world_kind,
            account_id,
            glyph_account_id,
            entity_id,
            spawn_point,
            profile: None,
            embedded_ids: Vec::new(),
        }
    }

    /// This context with the player's profile and the fresh ids of its own entity's embedded
    /// entities.
    #[must_use]
    pub fn with_profile(mut self, profile: PlayerProfile, embedded_ids: Vec<u64>) -> Self {
        self.profile = Some(profile);
        self.embedded_ids = embedded_ids;
        self
    }

    /// The ids of the player's own entity: its entity id and [`EntryContext::embedded_ids`].
    #[must_use]
    pub fn own_ids(&self) -> OwnIds {
        OwnIds {
            entity: self.entity_id,
            embedded: self.embedded_ids.clone(),
        }
    }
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
            .field("profile", &self.profile)
            .field("embedded_ids", &self.embedded_ids.len())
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

    /// The map columns [`WorldEntryContent::map_data`] sends, as their `WORLD_MAP_DATA` messages
    /// in the order sent; empty when it sends none. Columns carry no per-player values, so these are
    /// the messages every entry gets. Map streaming starts from them: they count as sent, and the
    /// terrain beyond them copies their floor ([`crate::world::columns`]).
    fn map_columns(&self) -> Vec<RawMessage> {
        Vec::new()
    }

    /// The health the entry gives the player, when its own entity holds one: the player's maximum
    /// (OBSERVED: the official regeneration stops at the entry's value,
    /// docs/research/s8-mob-attacks.md section 5). `None` when the content gives none.
    fn player_health(&self) -> Option<f64> {
        None
    }

    /// How many fresh entity ids each entry's own entity needs besides the player's: the
    /// entities it embeds, such as the abilities of its ability bar. troved hands them out from
    /// its entity counter ([`EntryContext::embedded_ids`]). 0 by default.
    fn embedded_entities(&self) -> usize {
        0
    }

    /// The starter class's wire number ([`crate::world::classes`]), when the content's own
    /// entity is a generic profile with one: classes are then owned, a new player owning only
    /// this one ([`trove_world::RegistryOptions::starter_class`]). `None` by default: every
    /// class is available.
    fn starter_class(&self) -> Option<i64> {
        None
    }

    /// The entity the other players get of a player of this content, as `WORLD_PLAYER_FULL_DATA`
    /// field 1 carries it before deflating ([`crate::protocol::player_full_data_of`]): the player
    /// `profile` describes (name, active class, position, facing, current health, and the classes
    /// it owns where known), with `ids`, the ids its own entity got, so that every client names
    /// its abilities alike, and `social_id`, the id its own entity carries (the local account id,
    /// as [`EntryContext::account_id`] gives it to [`WorldEntryContent::player_loaded`]). `None`
    /// (the default) for content whose players the others see as troved's minimal entity,
    /// transform and class only ([`crate::protocol::player_entity`]).
    fn others_entity(
        &self,
        _profile: &PlayerProfile,
        _ids: &OwnIds,
        _social_id: i64,
    ) -> Option<Vec<u8>> {
        None
    }

    /// What the other players get when a player of this content switches to
    /// `profile.active_class`: the components of a `WORLD_ENTITY_UPDATE` of its entity as
    /// `(wire, body)` pairs, each body the one its others' entity
    /// ([`WorldEntryContent::others_entity`]) then holds, the abilities named by `ids` as there.
    /// The world host sends them in the order of the official update. `None` (the default) for
    /// content whose players' class the others learn from the class component alone
    /// ([`crate::protocol::class_update`]).
    fn class_change_components(
        &self,
        _profile: &PlayerProfile,
        _ids: &OwnIds,
    ) -> Option<Vec<(u64, Vec<u8>)>> {
        None
    }

    /// The equipment component's body (0x84) of a player of class `class` whose chosen block is
    /// at global inventory slot `placeable`, for content whose players troved builds
    /// ([`BuiltEntryContent`]); `None` (the default) otherwise.
    fn equipment(&self, _class: i64, _placeable: Option<i64>) -> Option<Vec<u8>> {
        None
    }

    /// Whether global inventory slot `slot` holds a block a built player can choose; `false` (the
    /// default) for content that does not build players.
    fn holds_block(&self, _slot: i64) -> bool {
        false
    }

    /// The own-entity components a class switch rewrites for a player troved builds, now in
    /// `profile.active_class`, with fresh ids for its abilities from `ids`; `None` (the default)
    /// for content that does not build players.
    fn class_switch(&self, _profile: &PlayerProfile, _ids: &OwnIds) -> Option<Vec<(u64, Vec<u8>)>> {
        None
    }

    /// Whether troved builds this content's players ([`BuiltEntryContent`]); `false` (the
    /// default) otherwise.
    fn builds_players(&self) -> bool {
        false
    }
}

/// Synthetic entry contents for the tests of other modules: the generic profile on its shared
/// entry, and built players of made-up class bodies.
#[cfg(test)]
pub(crate) mod testing {
    pub(crate) use super::assembled::testing as assembled;
    pub(crate) use super::built::testing as built;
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
        let entry = EntryContext::new(
            1,
            "hub",
            WorldKind::Hub,
            3,
            900_000_000_000_042,
            77,
            [0, 32, 0],
        );
        let content = MinimalEntryContent;
        assert_eq!(content.highest_entity_id(), 0);
        let ids = |messages: Vec<RawMessage>| -> Vec<u32> {
            messages
                .into_iter()
                .map(|message| message.type_id)
                .collect()
        };
        assert_eq!(ids(content.map_data(&entry)), [wire::WorldMapData::TYPE_ID]);
        assert!(
            content.map_columns().is_empty(),
            "the empty WORLD_MAP_DATA is no column"
        );
        assert_eq!(ids(content.world_data(&entry)), [wire::WorldData::TYPE_ID]);
        let loaded = content.player_loaded(&entry);
        assert_eq!(protocol::parse_local_player_loaded(&loaded[0]), Some(77));
        // The others see its players as troved's minimal entity, and a class switch as the class.
        let profile = PlayerProfile::new("Zq", 6, [0.5, 32.0, 0.5]);
        let own = entry.own_ids();
        assert_eq!(content.others_entity(&profile, &own, 3), None);
        assert_eq!(content.class_change_components(&profile, &own), None);
    }

    #[test]
    fn debug_masks_the_glyph_account_id_and_leaves_the_name_out() {
        let entry = EntryContext::new(
            1,
            "hub",
            WorldKind::Hub,
            3,
            900_000_000_000_042,
            77,
            [0, 32, 0],
        )
        .with_profile(
            PlayerProfile::new("Zqdebugmarker", 4, [1.5, 90.0, -2.5]),
            vec![900, 901],
        );
        assert_eq!(entry.wire_world_id, protocol::wire_world_id(1));
        assert_eq!(
            entry.own_ids(),
            OwnIds {
                entity: 77,
                embedded: vec![900, 901]
            }
        );
        let text = format!("{entry:?}");
        assert!(!text.contains("900000000000042"), "{text}");
        assert!(!text.contains("Zqdebugmarker"), "{text}");
        assert!(text.contains("entity_id: 77"), "{text}");
        assert!(text.contains("embedded_ids: 2"), "{text}");
    }
}
