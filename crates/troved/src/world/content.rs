//! What the server sends while a player enters a world, and what troved builds for the world
//! besides: the hub entry, the players, the mobs and the store's class page.
//!
//! P1 shows only that the entry's messages arrive and what they trigger, not their content
//! (docs/research/p1-message-layer.md sections 3.2, 3.3 and 5): `WORLD_MAP_DATA` on the
//! map-data connection makes the client send `WORLD_READY`; `WORLD_DATA` after the channel join
//! starts its loading; `WORLD_LOCAL_PLAYER_LOADED` names its own entity, and P1 drops it unless
//! a `WORLD_DATA` came first; `WORLD_PLAYER_FULL_DATA` carries the joining player's serialized
//! state.
//!
//! S1 showed far more (docs/research/s2b-s7a-login-anatomy.md sections 4 and 5): a world object in
//! `WORLD_DATA`, a burst of about 350 spawns, 26 to 28 world services, 64 map columns, and the
//! own entity of about 500 KB in `WORLD_LOCAL_PLAYER_LOADED` field 2. `trovecap world-entry
//! --without-own-entity` cuts such an entry out of a redacted capture without the own entity
//! (format `troveps-world-entry/2`, read by [`CapturedEntryContent`]). [`HubEntry`] holds its parts
//! as a world model, typed where the schema set describes them (docs/refactor.md step 4.3), and
//! gives every player the entry with troved's own values put in and its own entity as
//! [`PlayerBuilder`] builds it from the game's data and troved's records ([`PlayerProfile`],
//! [`OwnIds`]; PLAN.md, milestone A). troved serves it through [`crate::ServerBuilder::hub_entry`];
//! its tests serve [`HubEntry::synthetic`]: a synthetic shared entry, and players built from
//! made-up class bodies without an install.
//!
//! One service of the hub entry is troved's own: the atlas ([`atlas_body`]), which lists the hub
//! and a tier per zone level, each locked by the client below its power rank (docs/worlds-plan.md
//! step W9).
//!
//! What the other players get of a player, and of its class switches, is the builder's to say
//! ([`HubEntry::others_entity`], [`HubEntry::class_change_components`]): the player's own entity
//! without what only its owner gets.
//!
//! [`MobCatalog`] builds the births of the mobs an admin's `!spawn` brings into being, from the
//! install's prefabs and the component schema (docs/refactor.md step 4.2; through
//! [`crate::ServerBuilder::mobs`]). [`SpawnTemplates`], from a file `trovecap spawn-templates`
//! wrote, holds the mob births the official server sent, which `!spawn` copied before; it is
//! still read and checked when `world.spawn_templates` names one, and goes once the built births
//! have shown themselves on the real client.
//!
//! [`ClassPage`] is the store's class page (`crate::world::shop`), built from troved's class
//! table with every class at 0 credits (docs/refactor.md step 4.1), and [`Catalog`] the store
//! it is part of, with data/store.yaml's products and each player's Deals tab ([`DealBook`]).
//! [`ProductBooks`], from a file `trovecap product-books` wrote, is still read and checked when
//! `world.product_books` names one ([`crate::ServerBuilder::product_books`]), but the store no
//! longer answers from it; it goes once the built page has shown itself on the real client.

mod atlas;
mod built;
mod captured;
mod catalog;
mod costume;
mod deals;
mod dungeon_map;
mod entry;
mod look;
mod mobs;
mod player;
pub(crate) mod products;
mod rewards;
mod sales;
pub(crate) mod spawns;
mod store;

use std::fmt;

use trove_codec::generated::exe_103_457 as wire;
use trove_store::{WorldKind, mask_glyph_id};

pub use self::atlas::{
    ATLAS_SERVICE, HUB_ITEM, HUB_ITEM_ID, HUB_NODE, LOBBY_ITEM_ID, LOBBY_LEVEL, TIER_ITEM,
    atlas_body, item_tier, node_key, tier_item_id,
};
pub use self::built::{
    ALLY_KIND, BASE_STATS_FORMAT, BaseStats, BaseStatsError, COLLECTION_KINDS, Changes, ClassBody,
    CollectionKind, EMBLEM_KIND, Equippable, MASTERY, MOTION_MODE, NONE_BY_DEFAULT, OWN_COMPONENTS,
    OWNED_KINDS, PLAYER_BOUNDS, PLAYER_GRAVITY, Pick, PlayerBuilder, PlayerBuilderError,
    START_LEVEL, STARTER_BLOCK_COUNT, STARTER_BLOCKS_DIR, STAT_COUNT, SYNTHETIC_MARK, tower_update,
};
pub use self::captured::{CapturedEntryContent, CapturedError, CapturedSummary};
pub(crate) use self::captured::{decode_base64, json_problem, parse_line};
pub use self::catalog::{CREDITS, CUBITS, Catalog, StoreData};
pub(crate) use self::catalog::{Claiming, Cost, GRANT_ITEM, GRANT_RECIPE, Product, item_refusal};
pub use self::costume::{ATTACHMENTS, COSTUME, Costumes, EFFECTS, boat_mappings, with_secondary};
pub use self::deals::{DEALS, DealBook, DealView, Deals};
pub use self::dungeon_map::{
    DUNGEON_LAIR, DUNGEON_LARGE, DUNGEON_MAP, DUNGEON_RECIPE, MapRecord, cell_key,
    dungeon_map_body, dungeon_map_body_with, map_type,
};
pub(crate) use self::entry::captured_plot;
pub use self::entry::{
    CapturedPlot, HUB_ONLY_SERVICES, HubEntry, HubEntryError, HubEntrySummary, ServiceEntity,
};
pub use self::look::{
    GearLooks, HELMET_HIDES_FACE, Head, ItemLook, Look, Part, Restyle, STYLE_SLOTS, Style, Worn,
    default_appearance_type,
};
#[cfg(test)]
pub(crate) use self::mobs::plain_view;
pub use self::mobs::{
    ACTIVATION_COMPONENTS, BIRTH_COMPONENTS, CREATURE_KIND, HUB_TAG, MOB_SLOTS, MOB_STATS,
    MinionBirth, MobCatalog, MobPrefab, MobRefusal, dressed_pieces, familiar_birth, minion_birth,
    minion_states_wire,
};
pub use self::player::{MasteryShown, OwnIds, PlayerProfile};
pub use self::products::{ProductBooks, ProductBooksError, ProductBooksSummary};
pub use self::rewards::{CapRow, ChestRow, ClaimsRow, RewardsData};
pub use self::sales::Sales;
pub use self::spawns::{SpawnTemplates, SpawnTemplatesError, SpawnTemplatesSummary};
pub use self::store::{
    CLASS_PAGE, ClassPage, ClassProduct, GRANT_PLAYER_CLASS, IMAGE_NAMES, PAYMENT_METHODS,
    PRICE_CURRENCY, PRODUCT_NAMES, PurchaseRefusal, class_of_entitlement, class_of_grant,
    class_product, empty_book, image_name, product_name, purchase_granted, purchase_refused,
    transaction_id,
};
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
    /// troved fills it in at `WORLD_READY`, before [`HubEntry::player_loaded_messages`]; `None`
    /// before.
    pub profile: Option<PlayerProfile>,
    /// Fresh entity ids for the entities the own entity's ability bar embeds (its abilities and
    /// chosen collectables), [`HubEntry::embedded_entities`] of them, from troved's entity
    /// counter; filled in with [`EntryContext::profile`].
    pub embedded_ids: Vec<u64>,
    /// Today's weekday, Monday 0, which the entry's Daily Bonus service shows, with the
    /// `OnLoginBonus` that opens the Welcome screen on it after the own line (rewards design
    /// section 4.4); `None`, neither, for an entry rendered outside a world host.
    pub weekday: Option<i64>,
    /// The `leaderboardcontest` service's 0x2E6, built at the entry (badges and leaderboards
    /// design section 4.6); `None`, the captured one, for an entry rendered outside a world host.
    pub contests: Option<Vec<u8>>,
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
            weekday: None,
            contests: None,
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
            .field("weekday", &self.weekday)
            .field("contests", &self.contests.as_ref().map(Vec::len))
            .finish()
    }
}

/// Synthetic hub entries and builders for the tests of other modules: built players of made-up
/// class bodies.
#[cfg(test)]
pub(crate) mod testing {
    pub(crate) use super::built::testing as built;
    pub(crate) use super::entry::testing as entry;
}

#[cfg(test)]
mod tests {
    use super::*;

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
