//! What the server sends while a player enters a world, and what trvd builds for the world
//! besides: the hub entry, the players, the mobs and the store's class page.
//!
//! A real entry (S1, docs/research/s2b-s7a-login-anatomy.md sections 4 and 5) holds a world object
//! in `WORLD_DATA`, about 350 spawns, 26 to 28 world services, 64 map columns and an own entity of
//! about 500 KB in `WORLD_LOCAL_PLAYER_LOADED` field 2. `trvcap world-entry
//! --without-own-entity` cuts one out of a redacted capture (format `trv-world-entry/2`, read
//! by [`CapturedEntryContent`]). [`HubEntry`] holds its parts as a world model and gives every
//! player the entry with trvd's values put in and an own entity built by [`PlayerBuilder`]
//! ([`PlayerProfile`], [`OwnIds`]). Tests use [`HubEntry::synthetic`], which needs no install.
//!
//! The hub entry's atlas is trvd's own ([`atlas_body`]). [`MobCatalog`] builds the births of the
//! mobs an admin's `!spawn` brings into being, and [`ClassPage`] and [`Catalog`] are the store.

mod atlas;
mod built;
mod calendar;
mod captured;
mod catalog;
mod challenges;
mod costume;
mod deals;
mod dungeon_map;
mod entry;
mod lines;
mod live_events;
mod look;
mod minigames;
mod mobs;
mod player;
mod rewards;
mod sales;
mod store;

use std::fmt;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_store::{WorldKind, mask_glyph_id};

pub use self::atlas::{
    ATLAS_SERVICE, HUB_ITEM, HUB_ITEM_ID, HUB_NODE, LOBBY_ITEM_ID, LOBBY_LEVEL, SKY_ITEM_ID,
    TIER_ITEM, adventure2_item, atlas_body, atlas_item_ids, item_tier, node_key, tier_item_id,
};
pub use self::built::{
    ALLY_KIND, BASE_STATS_FORMAT, BaseStats, BaseStatsError, COLLECTION_KINDS, Changes, ClassBody,
    CollectionKind, DEFAULT_MAGRIDER, DEFAULT_MOUNT, EMBLEM_KIND, EMBLEM_SLOT_TYPES, Equippable,
    FLASK_USER, GEODE_MASTERY, MASTERY, MOST_LAUNCHERS, MOTION_MODE, NONE_BY_DEFAULT,
    OWN_COMPONENTS, OWNED_KINDS, PLAYER_BOUNDS, PLAYER_GRAVITY, PVP_MASTERY, Pick, PlayerBuilder,
    PlayerBuilderError, RECALL_OBJECTIVE, RECALL_OBJECTIVE_DONE_MS, START_LEVEL,
    STARTER_BLOCK_COUNT, STARTER_BLOCKS_DIR, STAT_COUNT, SYNTHETIC_MARK, TUTORIAL_COMPONENT,
    collection_field, default_pole, favorites_map, tower_update,
};
#[cfg(test)]
pub(crate) use self::calendar::tests as calendar_testing;
pub(crate) use self::calendar::year_of;
pub use self::calendar::{Bonus, Calendar, CalendarData, Occurrence, Shown, Today, Welcome};
pub use self::captured::{CapturedEntryContent, CapturedError, CapturedSummary};
pub(crate) use self::captured::{decode_base64, parse_line};
pub use self::catalog::{CREDITS, CUBITS, Catalog, StoreData};
pub(crate) use self::catalog::{
    Claiming, Cost, GRANT_AUCTION_SLOT, GRANT_EXPANSION, GRANT_ITEM, GRANT_ITEM_LIMIT_EXPANSION,
    GRANT_RECIPE, Product, granted_collectable, item_refusal,
};
pub(crate) use self::challenges::splitmix64;
pub use self::challenges::{ChallengesData, Override, Run, Schedule};
pub use self::costume::{ATTACHMENTS, COSTUME, Costumes, EFFECTS, boat_mappings, with_secondary};
pub use self::deals::{DEALS, DealBook, DealView, Deals};
pub use self::dungeon_map::{
    DUNGEON_LAIR, DUNGEON_LARGE, DUNGEON_MAP, DUNGEON_OUTPOST, DUNGEON_RECIPE, MapRecord, cell_key,
    dungeon_map_body, dungeon_map_body_with, dungeon_map_cells, map_records, map_records_found,
    map_type,
};
pub use self::entry::{
    CapturedPlot, HUB_ONLY_SERVICES, HubEntry, HubEntryError, HubEntrySummary, PlazaPlacement,
    ServiceEntity,
};
pub(crate) use self::entry::{
    FISHING_SERVICE, as_placed, captured_plot, spawn_components, spawn_position, spawn_prefab,
};
pub use self::lines::FileError;
#[cfg(test)]
pub(crate) use self::lines::write_lines;
pub(crate) use self::lines::{JsonLines, open};
#[cfg(test)]
pub(crate) use self::live_events::testing as live_events_testing;
pub use self::live_events::{
    CHAOS_CRAFTER, CHAOS_FORGE_X, EventSchedule, Events, SCHEDULE_COMPONENT,
};
pub use self::look::{
    CustomHead, CustomHeads, GearLooks, HELMET_HIDES_FACE, Head, ItemLook, Look, POLE_HIDES_WEAPON,
    POLE_POINT, Part, Restyle, STYLE_SLOTS, Style, Worn, applied_head, default_appearance_type,
};
/// The head component, 0xDC (`CustomHeadComponent`).
pub(crate) const HEAD_COMPONENT: u64 = look::HEAD;
/// The rig component, 0x50.
pub(crate) const RIG_COMPONENT: u64 = look::RIG;
pub use self::minigames::{
    Game, Minigames, MinigamesData, PvpData, PvpMode, PvpTeam, levels_reached,
};
#[cfg(test)]
pub(crate) use self::mobs::plain_view;
pub use self::mobs::{
    ACTIVATION_COMPONENTS, BIRTH_COMPONENTS, CREATURE_KIND, HUB_TAG, MOB_SLOTS, MOB_STATS,
    MinionBirth, MobCatalog, MobPrefab, MobRefusal, delve_birth, delve_state_count, dressed_pieces,
    familiar_birth, minion_birth, minion_states_wire, own_states_wire, placed_npc_behaviour,
};
pub use self::player::{
    AllyLook, ChaosFactorShown, ClientFlags, Collected, Favorites, MasteryShown, NameColours,
    OwnIds, PlayerProfile, Recent, RecentLists,
};
pub use self::rewards::{
    CapRow, ChestRow, ClaimsRow, FiveStarRow, ParagonRow, PrimeTimeRow, RewardsData, StarBarRow,
};
pub use self::sales::Sales;
pub use self::store::{
    CLASS_PAGE, ClassOffer, ClassOrder, ClassPage, ClassProduct, GRANT_PLAYER_CLASS, IMAGE_NAMES,
    PAYMENT_METHODS, PRODUCT_NAMES, PurchaseRefusal, class_of_entitlement, class_of_grant,
    class_product, empty_book, image_name, product_name, purchase_granted, purchase_refused,
    transaction_id,
};
use crate::protocol;

/// Everything trvd knows about a player entering a world, for building entry messages.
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
    /// The entity id trvd gave the player in this world.
    pub entity_id: u64,
    /// Where the player appears, in block coordinates.
    pub spawn_point: [i32; 3],
    /// The player as its own entity shows it (name, class, position), once it is in its world:
    /// trvd fills it in at `WORLD_READY`, before [`HubEntry::player_loaded_messages`]; `None`
    /// before.
    pub profile: Option<PlayerProfile>,
    /// Fresh entity ids for the entities the own entity's ability bar embeds (its abilities and
    /// chosen collectables), [`HubEntry::embedded_entities`] of them, from trvd's entity
    /// counter; filled in with [`EntryContext::profile`].
    pub embedded_ids: Vec<u64>,
    /// Today's weekday, Monday 0, plus 7 in a Bonus Week (its f3), which the entry's Daily Bonus
    /// service shows, with the
    /// `OnLoginBonus` that opens the Welcome screen on it after the own line; `None`, neither, for
    /// an entry rendered outside a world host.
    pub weekday: Option<i64>,
    /// The `leaderboardcontest` service's 0x2E6, built at the entry; `None`, the captured one, for
    /// an entry rendered outside a world host.
    pub contests: Option<Vec<u8>>,
    /// The `challengeservice` service's 0x24E, the world's hourly challenge built at the entry;
    /// `None`, the captured one, for an entry rendered outside a world host.
    pub challenge: Option<Vec<u8>>,
    /// The `worldpermissions` service's 0xE4, a club's world's zone records built at the entry;
    /// `None`, the captured one, in any other world.
    pub world_permissions: Option<Vec<u8>>,
    /// The `scheduledeventservice`'s 0x2FA, the live events brought up to the entry
    /// ([`EventSchedule`]); `None`, the captured one, for an entry rendered outside a world host.
    pub live_events: Option<Vec<u8>>,
    /// Components of the services the world added to the entry, built at the entry in place of
    /// their own (a club's world's chests with the club's slots,
    /// `crate::protocol::clubs::club_entry_bodies`): each the service's entity id, the component
    /// and its body.
    pub service_bodies: Vec<(u64, u64, Vec<u8>)>,
    /// The world's clock when the part rendered goes out ([`protocol::WorldTime`]): `WORLD_DATA`'s
    /// f9 and the `WORLD_004DBA16` after the own privilege event; `None`, the descriptor as built
    /// and no clock message, for an entry rendered outside a world host.
    pub world_time: Option<protocol::WorldTime>,
    /// A club's world's like count, `WORLD_DATA`'s definition f11 (`crate::protocol::with_world_likes`);
    /// `None`, the descriptor as built.
    pub world_likes: Option<u32>,
    /// Whether the localized notices go after the own line rather than before the permission
    /// state (an adventure2 world's `entry.notices`, libretrv_world::worlds::adventure2::Notices).
    pub notices_last: bool,
    /// Whether `OnLoginBonus` opens the Welcome screen after the own line (an adventure2 world's
    /// `entry.welcome`; never in a tutorial world).
    pub welcome: bool,
}

impl EntryContext {
    /// A context without a profile yet.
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
            challenge: None,
            world_permissions: None,
            live_events: None,
            service_bodies: Vec::new(),
            world_time: None,
            world_likes: None,
            notices_last: false,
            welcome: world_kind != WorldKind::Tutorial,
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
            .field("challenge", &self.challenge.as_ref().map(Vec::len))
            .field("live_events", &self.live_events.as_ref().map(Vec::len))
            .field("world_time", &self.world_time)
            .field("world_likes", &self.world_likes)
            .field("notices_last", &self.notices_last)
            .field("welcome", &self.welcome)
            .finish()
    }
}

/// Synthetic hub entries and players of made-up class bodies, for other modules' tests.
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
