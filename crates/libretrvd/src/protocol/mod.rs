//! Every wire choice trvd makes, in one place, with where it comes from.
//!
//! The message set, type ids and field numbers come from the schema set `exe-103-457` (generated
//! types in `libretrv_codec::generated::exe_103_457`). Each function says where its form comes from:
//!
//! - **OBSERVED**: the official server sent this form in S1 (the cited section).
//! - **P1**: the form follows directly from what P1 checks (the cited section of
//!   p1-message-layer.md).
//! - **INFERRED**: chosen here to fit what S1 and P1 show where they say nothing more.
//! - **PROVISIONAL**: a placeholder until a capture shows the official form. Change these here,
//!   and only here.
//!
//! A few choices act on behaviour rather than on message content, so they live where they act.
//! They are listed here so that this module stays the one index of what a capture may change:
//!
//! | Choice | Where | Basis |
//! |---|---|---|
//! | Server messages go out one per flag-0 frame, except the AS's `NET_NM` groups, which share a frame as in S1 | `net` (`Conn::send`, `Conn::send_frame`), [`login_notices`] | AS: OBSERVED (s2b-s7a section 8, all flag 0); world and map data send flag 1 officially, PROVISIONAL |
//! | A refused login is closed without a reply | `auth` | PROVISIONAL: S1 shows no refusal |
//! | The `NET_NM` messages go out once the client's `SD_LOGIN_FOLLOWUP` came | `auth` | OBSERVED (s2b-s7a section 1.1) |
//! | The client constant of `AUTH_LOGIN` and `WORLD_LOGIN` is left out unread before the login is decoded ([`without_client_constant`]) | `auth`, `world::game` | INFERRED: its wire and width were lost to redaction (s2b-s7a section 2.2) |
//! | The world handshake answers the version only; whether a login waits for this account and world, and its token, are checked at `WORLD_LOGIN` and refused with [`world_login_refused`] | `world::game` | INFERRED: P1 treats a world ack without field 0 like the AS version refusal (sections 3.2, 4.10); the refusal's form is FACT from the client's handler ([`world_login_refused`]) |
//! | The AS connection owns a session until the world login; afterwards any open connection keeps it | `sessions` | OBSERVED: the AS stays open for the whole session (s2b-s7a section 3.4) |
//! | The `AUTH_RESP1` token stays good for every world login of its session | `sessions` | OBSERVED (s2b-s7a section 7) |
//! | The client's logout notice ([`logout_reason`]) ends the session cleanly | `auth` | OBSERVED (s2b-s7a section 3.4) |
//! | A world port tells game and map-data connections apart by the first message | `world` | OBSERVED: map data goes to the world connection's IP and port (s1-capture-results section 4.1) |
//! | `WORLD_DATA` goes out at the first channel join, or at `WORLD_READY` if no join came | `world::game` | OBSERVED order (s2b-s7a section 4.1) |
//! | A world trvd lays out itself gets its own `WORLD_DATA` ([`world_data`]): the world definition built from the layout libretrv-world generates its ground from, every field trvd does not model at the client's default; the hub keeps the captured one | `protocol::world_data` | FACT classes and layout (w2 sections 1 to 5); OBSERVED forms |
//! | The map-data connection answers with the ack-ack at once and sends its map data [`MAP_DATA_AFTER_WORLD_DATA`] after the world connection has sent `WORLD_DATA` | `world::mapdata`, `sessions` | OBSERVED order (s2b-s7a section 4.1); the delay is INFERRED |
//! | The map-data connection stays open until the world connection ends | [`MAP_DATA_LIFETIME`] | OBSERVED (s1-capture-results section 4.1) |
//! | `NET_KEEPALIVE` every `timeouts.keepalive` (2 s) on the AS only, and an answer to every [`auth_ping_answer`]; none on world or map data; map data gets [`mapdata_ping`] instead | `auth`, `world::mapdata`, config | OBSERVED (s1-capture-results section 4.2) |
//! | No client-silence limit by default (`timeouts.idle` 0) | config | INFERRED: the real client is never silent for long, but a limit would only add a way to lose it |
//! | Dead peers are found by the transport: trvd's own writes, `TCP_USER_TIMEOUT` and `SO_KEEPALIVE` after `timeouts.dead_peer` | `net` (`tune_socket`) | INFERRED: what replaces the silence limit (docs/flows.md section 1, step 11) |
//! | A send the client takes no data of for `timeouts.idle` (60 s when off) closes the connection | `net` (`Conn::send`) | INFERRED: a client that stops reading is as lost as a silent one |
//! | Before login, a frame above `limits.max_login_frame` ([`DEFAULT_MAX_LOGIN_FRAME`]) closes the connection unparsed | `net` (`Conn::recv`) | INFERRED: what a login holds; the largest client body in S1 was 1,424 bytes |
//! | Messages are parsed within [`PRE_AUTH_LIMITS`] until the connection's login, within [`IN_GAME_LIMITS`] after; after the login a message whose fields do not parse is skipped, not counted as an anomaly | `net` (`Conn::recv`), typed decoding in `auth` and `world` | INFERRED; S1's client sends messages a codec may not read (s1-gameplay-messages section 8) |
//! | What the server sends during a world entry: the official entry, cut from a capture without the own entity, its parts held as the schema set's structs where it has them, trvd's ids put in and the player's own entity built | [`crate::HubEntry`] | OBSERVED: S1's entry (s2b-s7a sections 4 and 5), with which the real client enters (s4-real-client-results) |
//! | Players appear on the world's spawn block as libretrv-world gives it (the hub's: 63, 85, 64) | `world` | OBSERVED for the hub (s1-gameplay-messages section 3.4); libretrv-world's terrain otherwise |
//! | Entity ids come from libretrv-world's one counter for the whole process ([`libretrv_world::EntityIds`]): a player's and those its own entity embeds handed out at the world login, a placed object's the first time libretrv-world shows it to a player, a mob's and its ability's at its birth, and a class switch's new entities' when the world host makes them | `server`, libretrv-world `PlayerSeed::entity`, `ObjectView::entity`, `Registry::spawn_mobs`, `Registry::next_entity_id` | INFERRED: unique across worlds, known to the entry content |
//! | The world's id on the wire is negative ([`wire_world_id`]) | `world` | OBSERVED sign; the value is INFERRED |
//! | `MovementUpdate` ([`crate::world::net_event::movement_update`]) goes through libretrv-world, which applies its interest radius; the mover gets [`confirm_event`], the others [`transform_update`] | `world::game`, `world::host` | OBSERVED forms (s1-gameplay-messages section 3) |
//! | A player's outbox holds 512 frames and 1 MiB; past half, messages wait and go out joined, and only a client that stopped reading loses movement, then its connection | `world::host` | ours |
//! | `WORLD_NET_EVENT` `SetClass` switches the class and is answered with [`class_switch_reply`]; `SetSubclass` with [`subclass_reply`]; the game actions (ping, jumps, facing, conveyances, interactions) are answered and relayed with the builders of the section "Game actions" below; any other event is logged by name and parameter kinds and ignored, the connection kept | `world::game`, `world::actions` | OBSERVED (s1-gameplay-messages section 4, s7-net-events) |
//! | The store's events of component 0xA6 are answered by `crate::world::shop` with the builders of the section "The store": the catalogue's books (`crate::world::content::Catalog`): the class page trvd builds from its class table at the prices and in the order of data/store.yaml's `class_page` row (`crate::world::content::ClassPage`), data/store.yaml's products on the Gems, Crystal, Dragons, More, Style, New and Unlocks tabs, an empty book for other categories; the payment methods, a class purchase paid for at the page's price and answered as the class coin's grant, anything else refused in S1's form; the account's wallet in the own 0xA6 (fields 1 and 2) at the entry and in an own update at each change; the own update after a class switch or purchase is a built player's class rebuilt by the builder | `world::game`, `world::shop` | OBSERVED forms (docs/research/showcase-store.md); the book's classes FACT; the purchase of a class INFERRED from the coin's grant |
//! | The client's class number names a class through one table, [`crate::world::classes::ClassNumbering`]; a number outside it is refused | `world::classes` | OBSERVED: the exe's class enum, 18 classes |
//! | Players arrive as [`player_full_data_of`] with the entity the hub entry builds for the others ([`crate::HubEntry::others_entity`]: the player's own entity less what only its owner gets), and leave as [`player_removed`]; the others learn of a class switch through an [`entity_update`] of the components it builds for them ([`crate::HubEntry::class_change_components`]), never a `SetClass` | `world::host` | OBSERVED messages (s1-gameplay-messages sections 4.3 and 5); the entities inside are INFERRED |
//! | A chat line (`SD_SEND_CHAT`) starting with `!` from an account in `admin.chat_accounts` is an admin command, answered with a [`system_line`] on the AS; every other line, a `!` line of anyone else included, is relayed as a [`player_line`] to the players who hear its channel (its world's say or world channel, a global channel of the same language, or a club's channel to its members with Listen) and echoed to the speaker | `auth`, `chat` | the system line's and the player line's forms OBSERVED (s2b-s7a section 2.5, s7-spawn-and-chat section 6.2); the commands are ours |
//! | `!spawn` brings a mob of the data's roster (data/mobs.yaml) into being for every player of the admin's world as a form-A [`object_spawn`] whose override list trvd builds over the mob's own prefab ([`crate::world::content::MobCatalog`]), then [`object_activation`] [`ACTIVATION_DELAY`] later; a player who enters later gets both after the players present; `!despawn` sends [`object_despawn`]. Where the mobs stand, their ids, what they do after their birth and every hit, a player's and a mob's, are libretrv-world's decisions, which `world::host` encodes with the builders of "Mobs and combat" below | `chat`, `world::host`, libretrv-world `Registry::spawn_mobs`, `Registry::strike`, `Registry::tick` | OBSERVED forms, values and timing (s7-spawn-and-chat sections 3 to 5, s7-mob-assets section 5.4); that the mobs S1 did not show take the same overrides is INFERRED |
//!
//! What this server never does: send `WORLD_XC_CHALLENGE`, invent a type id the
//! schema does not have. Known gaps, documented instead of filled:
//!
//! - **Cornerstones have their plots and the claim on the wire** (the `cornerstones` module).
//!   The rest, the slots and saving, is libretrv-world's (docs/flows.md section 8).

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, ParseLimits, RawMessage};

mod abilities;
mod auth;
mod boards;
mod broadcasts;
pub mod challenges;
mod claims;
pub mod clubs;
mod cornerstones;
mod crafting;
mod crystal_gear;
mod daily_bonus;
pub mod delves;
mod entities;
mod events;
pub mod garden;
mod invasions;
mod inventory;
mod loot;
mod mapdata;
mod market;
mod merchants;
mod metrics;
pub mod minigames;
mod new_player;
pub mod objectives;
mod progression;
mod quests;
mod social;
mod star_bar;
mod stats;
mod store;
mod titles;
mod tomes;
mod travel;
mod visibility;
mod world_clock;
mod world_data;
mod world_log;
mod world_login;

pub(crate) use abilities::FUEL_COMPONENT;
pub use abilities::{
    AbilityEntitySpawn, CooldownChange, EffectMap, InheritedStats, Model, PLAYER_TEAM,
    ability_entity_spawn, effects_delta, modifier_entry, nothing_dealt,
};
pub(crate) use abilities::{
    Allegiance, CooldownEntry, EffectAdd, EffectChange, EffectMapChange, EffectRefresh,
    EffectShown, ModifierEntry, cooldowns_update, effect_damage_received, effect_refresh_rpc,
    effects_update, mob_ai_flags, modifiers_update, on_damage_modified, set_combat_energy_local,
    set_hit_invincibility, set_ncharge_local, slot_touch,
};
pub(crate) use abilities::{FuelEntry, fuel_body, fuel_update, on_fuel_changed};
pub use auth::{
    AUTH_PING_STEP, GLOBAL_CHANNEL, RESP2_TOKEN_MIN, SAY_CHANNEL, TRADE_CHANNEL,
    TRADE_CHANNEL_CLASS, WORLD_CHANNEL, auth_handshake_accepted, auth_handshake_rejected,
    auth_ping_answer, auth_resp1, auth_resp2, chat_error, keepalive, login_notices, login_queue,
    login_received, login_refused, logout_reason, name_answer, name_prompt, net_nm, pending_queue,
    player_line, queue_place, queued, system_line, world_address, world_channel_name, world_info,
};
pub(crate) use auth::{
    CHAT_INVALID_FOR_CHANNEL, CHAT_NO_CHANNEL, CHAT_PLAYER_OFFLINE, CHAT_SPAM_REPORTED,
    CHAT_TARGET_DND, CHAT_TEXT_TOO_LONG, CHAT_TOO_MANY_CHANNELS, CHAT_TOO_MANY_MESSAGES,
    GLOBAL_CHANNEL_PREFIX, INFO_CHANNEL, LoginNotices, MAX_CHANNEL_NAME, PLAYER_LINE_KIND,
    SYSTEM_LINE_KIND, WHISPER_CHANNEL, WorldInfo, account_name, channel_list, chat_error_about,
    do_not_disturb, global_channel_joined, keyed_system_line, keyed_world_line, left_channel,
    presence_line, trade_channel_joined, whisper_echo, world_kind_number, world_line,
};
pub(crate) use auth::{CHAT_MUTED, auth_resp2_banned, language_code, login_locked, word_list};
pub use auth::{LOGIN_BANNED, SERVERS_LOCKED, muted_flag};
pub(crate) use boards::{
    BOARD_OK, BOARD_THROTTLED, BOARD_UNAVAILABLE, BoardRow, CONTESTS_COMPONENT, ContestTier,
    LEADERBOARDS_COMPONENT, board_entries, board_favorites_body, board_favorites_delta,
    club_board_entries, contests_body,
};
pub(crate) use broadcasts::{level_broadcast, loot_announcement, packed_colour, phone_line};
pub(crate) use claims::{
    ADHOC_CLASS, GIFT_TEXTS, PURCHASE_TEXT, adhoc_element, claim_all_answer, claim_answer,
    claim_id, claims_body, claims_delta, claims_update, delta_update,
};
pub use claims::{CLAIMS_COMPONENT, claim_element, seen_answer};
pub use cornerstones::{
    CORNERSTONES_COMPONENT, DEFAULT_SLOT_NAME, PLOT_COMPONENT, PLOT_PREFAB, PlotInfo,
    SIGN_COMPONENT, claim_effects, plot_spawn, ready_lights,
};
pub(crate) use cornerstones::{
    HeldCornerstones, SlotAnswer, chunk_lit, cornerstones_body, lighting_enabled, owner_damage,
    owner_update, plot_damage, plot_update, slot_answer,
};
pub use crafting::CRAFTING_COMPONENT;
pub(crate) use crafting::{
    CraftingChange, crafting_body, crafting_complete, crafting_update, random_collectable,
    recipe_learnt, recipe_unlock_fail, soul_consumed, station_spawn,
};
pub use crystal_gear::{CRYSTAL_GEAR_COMPONENT, CRYSTAL_GEAR_SERVICE, crystal_gear_entity};
pub(crate) use daily_bonus::{DAILY_BONUS_SERVICE, daily_bonus_body, login_bonus};
pub(crate) use entities::BOAT_KIND;
pub(crate) use entities::bullet_turned;
pub(crate) use entities::fishing_state_update;
pub(crate) use entities::no_ride_update;
pub(crate) use entities::walk_slow;
pub use entities::{
    ACTIVATION_DELAY, CLASS_COMPONENT, COLLISION_MASK, DEAD_COLLISION_MASK, DEAD_HIDE_MASK,
    FISHING_STATE_COMPONENT, HEALTH_COMPONENT, MOB_MOTION_COMPONENT, MOB_TEAM, MobState,
    MountState, RESPAWN_COLLISION_MASK, TOMBSTONE_PREFAB, TRANSFORM_COMPONENT, ally_activation,
    ally_pace, asset_spawn, build_mode_update, bullet_spawn_of, cell_origin, conveyance_component,
    conveyance_update, death_update, entity_update, fixture_slot_update, flight_quaternion,
    head_scale_update, health_component, health_update, hide_mask_component, hide_mask_update,
    input_update, locomotion_state, mob_cast, mob_healed, mob_healing, mob_locomotion,
    mob_motion_component, mob_pace, mob_state, mob_transform_component, object_activation,
    object_despawn, object_spawn, placed_object_position, placed_object_spawn, placed_object_yaw,
    player_full_data_of, player_removed, respawn_gate_open, transform_component, transform_update,
    walker_state, yaw_quaternion, zlib_unfinished,
};
pub(crate) use entities::{
    ALLY_TAG, BulletSpawn, CONVEYANCE_COMPONENT, CONVEYANCE_HIDE_REASON, EQUIPMENT_COMPONENT,
    MOB_STATES, ON_FOOT, PLACED_OBJECT_COMPONENT, QUICK_SLOT_COMPONENT, TURRET_IDLE, TURRET_SHOOT,
    WINGS_KIND, WINGS_SLOT, alive_update, ally_spawn, conveyance_body, conveyance_kind,
    death_save_update, facing_update, liquid_update, minion_target, mob_awoke, mob_position,
    mob_state_on, placed_object_spawn_with, predicted_spawn_of, prism_spawn, prop_spawn,
    respawn_gate_held, respawn_gate_reset, scale_update, slot_hide_update, standing_state,
    tombstone_spawn,
};
pub(crate) use entities::{Size, size_update};
pub(crate) use entities::{lock_update, loot_item_spawn, open_portal_spawn, vault_spawn};
pub(crate) use events::add_external_velocity;
pub use events::lockbox_opened;
pub use events::{
    COMBAT_TEXT_COMPONENT_ID, FISHING_COMPONENT_ID, HEALTH_COMPONENT_ID, HitKind,
    WORLD_TIME_SYNC_PERIOD, begin_interaction, cancel_interaction, class_switch_reply,
    confirm_event, cooldown_complete, end_interaction, lockbox_refused, mob_attack,
    net_event_message, subclass_reply, world_time_sync,
};
pub(crate) use events::{
    COOLDOWN_SOUND, apply_effects, box_consumed, buy_back_failed, consumable_blocked,
    deconstruct_failed, experience_coin_consumed, leap_velocity, title_item_refused,
    title_item_used, upgrade_finished,
};
pub(crate) use events::{
    CombatText, EMOTES, MASTERY_NO_SOURCE, ally_motion, apply_level_up_effects, cancel_fishing,
    completed_badge, damage_received, floor_set_completed, grant_experience, jump_begin_relay,
    jump_end_relay, mastery_experience, mob_motion, on_damage_dealt, on_death_save,
    on_player_death, on_player_resurrect, parts_lost, ping_answer, play_dying_effects,
    player_dying_effects, privilege_event, queue_combat_text, rotation_local, set_health_local,
    set_velocity, spawned_loot, spawned_lure, start_emote, teleport_to, track_experience,
    track_level_up, wings_movement,
};
pub(crate) use events::{active_interactable, aim_direction, dash_aim, dash_leap};
pub(crate) use events::{correct, glide_off, jump_landed, start_client_special};
pub(crate) use events::{favorites_update, swap_favorite_failed};
pub(crate) use events::{fishing_area_tag, fishing_nibble};
pub(crate) use invasions::{
    HUB_INVASION, INVASION_COMPONENT, SHADOW_INVASION, STANDARD_INVASION, explosion_spawn,
    invasion_body, will_spawn_invader,
};
pub(crate) use inventory::{
    DECONSTRUCTED, LookDelta, SlotOverrides, bought_update, chest_spawn, chest_update,
    container_body, container_body_with, container_delta, container_wire, deconstructed_body,
    deconstructed_update, equipment_change, inventory_update, inventory_update_with,
    item_expansions_body, item_expansions_update, item_pointer, karma_body, lockbox_update,
    quick_slots_body, service_inventory, slot_list, stored_item_update,
};
pub use inventory::{
    ITEM_EXPANSIONS, KARMA, Restyle, custom_item_notices, empty_slot, localized_notice,
};
pub use loot::{LOOT_KIND_BYTE, MAGIC_FIND_LINE, QUEUED_TEXT, magic_find_line, queued_text};
pub(crate) use loot::{loot_cube_collected, loot_cube_spawn};
pub use mapdata::{
    CellOverride, MAP_DATA_AFTER_WORLD_DATA, MAP_DATA_LIFETIME, MAPDATA_FIRST_PING,
    MAPDATA_PING_PERIOD, block_change, block_damage, column_manifest, column_owner, encoded_column,
    encoded_column_with, map_column, mapdata_ping, override_lists,
};
pub(crate) use mapdata::{MapDataLifetime, block_change_with, plant_stage, zone_state};
pub(crate) use market::{
    MARKET_GENERAL_FAILURE, MARKET_SERVER_UNAVAILABLE, MarketAnswer, MarketRequest,
    SEARCH_FILTERS_FIELD, SELL_FILTERS_FIELD, filter_echo, market_at_entry, market_update,
    own_listings, search_filter,
};
pub use market::{
    listing_details, listing_purchased, market_failure, market_listings, market_success,
};
pub use merchants::npc_purchase_counts;
pub(crate) use merchants::{
    NPC_PURCHASES_FIELD, STORE_IDLE, STORE_OPEN, npc_purchases_update, npc_store_catalogs_update,
    npc_store_event, purchase_completed, purchase_completed_official, store_activation,
    store_state,
};
pub use metrics::{METRICS_COMPONENT, SOULS_COMPONENT};
pub(crate) use metrics::{metrics_body, metrics_delta, souls_body, souls_delta};
pub use new_player::LOGIN_REWARDS_COMPONENT;
pub(crate) use new_player::{LoginDays, login_rewards_body, login_rewards_delta};
pub(crate) use progression::{
    PROGRESSION_COMPONENT, ProgressionShown, progression_body, progression_delta,
    refresh_progression,
};
pub use quests::{
    ASSAULT_SHAPE, Assaulted, HEART_QUEST_SHAPE, QUEST_COMPLETE_LINE, WORLD_QUESTS, heart_change,
    heart_spawn, invasion_change, kill_end, kill_shape, kill_spawn, prism_lifetime, quest_change,
    quest_spawn, world_quests_done,
};
pub(crate) use social::{
    DENIED_LIGHT, DENIED_NOT_FOUND, DENIED_POWER_RANK, DENIED_RESTRICTED, FRIEND_ALREADY,
    FRIEND_IGNORED, FRIEND_NO_SUCH_PLAYER, FRIEND_PENDING, FRIEND_RELATIONSHIP_EXISTS, FRIEND_SELF,
    FRIEND_TARGET_DND, JOIN_COOLDOWN, JOIN_DND, JOIN_NOT_INVITED, JOIN_TUTORIAL, SOCIAL_DECLINED,
    SOCIAL_FRIEND, SOCIAL_IGNORED, SOCIAL_INCOMING, SOCIAL_OUTGOING, SOCIAL_REMOVED, SocialView,
    Whereabouts, friend_error, invite_sent, request_denied, social_entry, social_list,
    world_invite, world_join_result,
};
pub use star_bar::{
    STAR_BAR_COMPONENT, STAR_BAR_FILLS, STAR_BAR_GOAL, StarBarShown, star_bar_body,
    star_bar_filled, star_bar_update,
};
pub use stats::{
    NO_SOURCE, STATS_WIRE, map_entry, modifier_obj, stats_body, stats_delta, stats_delta_sourced,
    stats_update_sourced,
};
pub use store::{
    ABILITY_BAR_COMPONENT, BONUS_COMPONENT_ID, CHAOS_COIN_USED, CHAOS_FACTOR_COMPONENT,
    CHAOS_FACTOR_FINAL, CHAOS_FACTOR_NAG, GRANT_COMPLETE_STATUS, GRANT_CONTAINER_ID,
    PENDING_ENTITLEMENTS_FIELD, REFERRALS_FIELD, STORE_COMPONENT, STORE_COMPONENT_ID,
    chaos_coin_consumed, chaos_factor_body, chaos_factor_notice, class_grant_reply, deal_update,
    deals_expirations, entitlement_key, entitlements_body, entitlements_settled, grant_complete,
    item_rpc_reply, patron_level_change, payment_methods, product_book_response, product_loaded,
    purchase_update, referrals_update, scheduled_event, store_event, wallet_body, wallet_update,
};
pub use titles::{
    NO_NAME_COLOUR, TITLE_SERVICE_COMPONENT, TITLES_COMPONENT, name_colours_update, titles_body,
    write_held_colours, write_preferred_colour,
};
pub use tomes::{TOMES_COMPONENT, Tomes, tome_filled, tome_nag, tomes_body, tomes_delta};
pub use travel::{
    GEODE_PORTAL_KEY, TRANSFER_FROM_GEODE_HUB, TRANSFER_GEODE_HUB, TRANSFER_KIND,
    WORLD_ACCESS_DENIED, WORLD_BLOCKED, WORLD_FULL, WORLD_INFO_AFTER_TRANSFER, WORLD_NOT_FOUND,
    WORLD_REQUIREMENTS_NOT_MET, WORLD_THROTTLED, channel_left, geode_universe,
    world_change_notices, world_change_refused, world_transfer,
};
pub(crate) use visibility::visibility_update;
pub use world_clock::{WORLD_DAY_SECONDS, WorldTime, with_world_time, world_clock};
pub use world_data::{
    ADVENTURE_DISPLAY, ADVENTURE_MODE, INVADER_CLASS, LOBBY_SCENARIO, NO_ZONE_LEVEL,
    PINNACLE_BIOME, PINNACLE_MUSIC, PLAYER_EFFECTS_CLASS, RUN_SCENARIO, SCENARIO_CLASS,
    SKY_DISPLAY, SKY_RESPAWN, SKY_SCENARIO, Scenario, TOWER_DISPLAY, TUTORIAL_DISPLAY, TWO_LEVELS,
    WORLD_DEFINITION_CLASS, WorldDefinition, ZONE_CLASS, Zone, portal_key, world_data,
};
pub use world_log::{
    HISTORY_LENGTH, LogEntry, WORLD_LOG_COMPONENT, favourite_added, favourite_removed, filetime,
    like_status_changed, with_world_likes, world_log_at_join,
};
pub use world_login::{
    PRE_CHALLENGE_FIELD_0, WORLD_LOGIN_REFUSED_CODE, post_login_ack_ack, world_handshake_accepted,
    world_handshake_rejected, world_login_finished, world_login_refused, world_pre_challenge,
};

/// Default `limits.max_login_frame`: the largest frame trvd reads before a connection has
/// logged in, 256 KiB.
///
/// INFERRED: the Glyph ticket XML plus a few fields fits with room for some 750 entitlements, and
/// it bounds what an unauthenticated client can make trvd parse (about 50 times its size).
pub const DEFAULT_MAX_LOGIN_FRAME: u32 = 256 * 1024;

/// How messages are parsed before a connection has logged in (the AS handshake, login and
/// follow-up, the world handshake and login, the map-data connection's first message):
/// libretrv-codec's strict preset (INFERRED, from the schema's login messages).
pub const PRE_AUTH_LIMITS: ParseLimits = ParseLimits::PRE_AUTH;

/// How messages are parsed once a connection has logged in: 1024 fields per message counting
/// nested ones, 8 levels of nesting and 64 messages per frame (INFERRED: what the real client sends
/// in game is small, s1-gameplay-messages section 3).
pub const IN_GAME_LIMITS: ParseLimits = ParseLimits {
    max_fields: 1024,
    max_depth: 8,
    max_messages: 64,
};

/// `AUTH_LOGIN` or `WORLD_LOGIN` without the client constant (field 3 and field 4), which trvd
/// never reads (OBSERVED: one value in all five S1 logins, s2b-s7a sections 2.2 and 7, its wire
/// lost to redaction); any other message unchanged.
#[must_use]
pub fn without_client_constant(mut message: RawMessage) -> RawMessage {
    let num = match message.type_id {
        wire::AuthLogin::TYPE_ID => 3,
        wire::WorldLogin::TYPE_ID => 4,
        _ => return message,
    };
    message.fields.retain(|field| field.num != num);
    message
}

/// Whether a handshake's version string is the profile's version-check string.
///
/// S1 shows `STABLE-103-455` in upper case in all five handshakes (H11, OBSERVED, s2b-s7a
/// section 3.3). Surrounding whitespace and case are ignored all the same, which costs the real
/// client nothing. INFERRED: a mismatch is refused (see [`auth_handshake_rejected`]).
#[must_use]
pub fn version_matches(received: &str, expected: &str) -> bool {
    received.trim().eq_ignore_ascii_case(expected.trim())
}

/// How far below zero trvd's world ids start on the wire: local world `n` is `-(OFFSET + n)`.
///
/// INFERRED. S1's world ids are negative (s2b-s7a section 3.2); the offset keeps trvd's in that
/// range and away from -1, a marker in `NM_WORLD_INFO` field 6.
pub const WIRE_WORLD_ID_OFFSET: i64 = 80_000;

/// The id of local world `local` on the wire (module docs, [`WIRE_WORLD_ID_OFFSET`]).
#[must_use]
pub fn wire_world_id(local: i64) -> i64 {
    WIRE_WORLD_ID_OFFSET.saturating_add(local).saturating_neg()
}

/// The answers of the login and world-entry steps, each the one the client's 120 s stage clock
/// waits on (FACT, data/telemetry.yaml `replies`), by name: what `timeouts.hold_answer` may hold.
pub const LOGIN_ANSWERS: [&str; 8] = [
    "AUTH_HANDSHAKE_ACK",
    "AUTH_RESP1",
    "WORLD_HANDSHAKE_ACK",
    "WORLD_PRE_CHALLENGE",
    "WORLD_LOGIN_FINISHED",
    "WORLD_DATA",
    "WORLD_LOCAL_PLAYER_LOADED",
    "WORLD_POST_LOGIN_ACK_ACK",
];

/// The type of login answer `name` ([`LOGIN_ANSWERS`]).
#[must_use]
pub fn login_answer(name: &str) -> Option<u32> {
    let types = [
        wire::AuthHandshakeAck::TYPE_ID,
        wire::AuthResp1::TYPE_ID,
        wire::WorldHandshakeAck::TYPE_ID,
        wire::WorldPreChallenge::TYPE_ID,
        wire::WorldLoginFinished::TYPE_ID,
        wire::WorldData::TYPE_ID,
        wire::WorldLocalPlayerLoaded::TYPE_ID,
        wire::WorldPostLoginAckAck::TYPE_ID,
    ];
    let at = LOGIN_ANSWERS.iter().position(|answer| *answer == name)?;
    Some(types[at])
}

/// Re-exported generated types of the schema set this build implements, so tests and tools use
/// the same ids as trvd.
pub use libretrv_codec::generated::exe_103_457 as messages;

/// The schema set whose generated types trvd is written against. A profile naming another
/// set is refused at startup: supporting it needs new generated types and a review of this
/// module.
pub const SCHEMA_SET: &str = "exe-103-457";

#[cfg(test)]
mod tests;
