//! Every wire choice trvd makes, in one place, with where it comes from.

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
    MOB_STATES, MOUNT_SLOT, ON_FOOT, PLACED_OBJECT_COMPONENT, QUICK_SLOT_COMPONENT, TURRET_IDLE,
    TURRET_SHOOT, WINGS_KIND, WINGS_SLOT, alive_update, ally_spawn, conveyance_body,
    conveyance_kind, death_save_update, facing_update, liquid_update, minion_target, mob_awoke,
    mob_position, mob_state_on, placed_object_spawn_with, predicted_spawn_of, prism_spawn,
    prop_spawn, respawn_gate_held, respawn_gate_reset, scale_update, slot_hide_update,
    standing_state, tombstone_spawn,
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
    WORLD_ACCESS_DENIED, WORLD_BLOCKED, WORLD_CHANGE, WORLD_FULL, WORLD_INFO_AFTER_TRANSFER,
    WORLD_NOT_FOUND, WORLD_REQUIREMENTS_NOT_MET, WORLD_THROTTLED, channel_left, geode_universe,
    world_change_notices, world_change_refused, world_transfer,
};
pub(crate) use visibility::visibility_update;
pub use world_clock::{WORLD_DAY_SECONDS, WorldTime, with_world_time, world_clock};
pub use world_data::{
    ADVENTURE_DISPLAY, ADVENTURE_MODE, GLOBAL_LOOT_TABLES, INVADER_CLASS, LOBBY_SCENARIO,
    NO_ZONE_LEVEL, PINNACLE_BIOME, PINNACLE_MUSIC, PLAYER_EFFECTS_CLASS, RUN_SCENARIO,
    SCENARIO_CLASS, SKY_DISPLAY, SKY_RESPAWN, SKY_SCENARIO, Scenario, TOWER_DISPLAY,
    TUTORIAL_DISPLAY, TWO_LEVELS, WORLD_DEFINITION_CLASS, WorldDefinition, ZONE_CLASS, Zone,
    portal_key, world_data,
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
pub const DEFAULT_MAX_LOGIN_FRAME: u32 = 256 * 1024;

/// How messages are parsed before a connection has logged in (the AS handshake, login and
/// follow-up, the world handshake and login, the map-data connection's first message):
/// libretrv-codec's strict preset.
pub const PRE_AUTH_LIMITS: ParseLimits = ParseLimits::PRE_AUTH;

/// How messages are parsed once a connection has logged in: 1024 fields per message counting nested
/// ones, 8 levels of nesting and 64 messages per frame. What the real client sends in game is
/// small.
pub const IN_GAME_LIMITS: ParseLimits = ParseLimits {
    max_fields: 1024,
    max_depth: 8,
    max_messages: 64,
};

/// `AUTH_LOGIN` or `WORLD_LOGIN` without the client constant (field 3 and field 4), which trvd
/// never reads (one value in all five S1 logins, its wire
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
#[must_use]
pub fn version_matches(received: &str, expected: &str) -> bool {
    received.trim().eq_ignore_ascii_case(expected.trim())
}

/// How far below zero trvd's world ids start on the wire: local world `n` is `-(OFFSET + n)`.
pub const WIRE_WORLD_ID_OFFSET: i64 = 80_000;

/// The id of local world `local` on the wire ([`WIRE_WORLD_ID_OFFSET`]).
#[must_use]
pub fn wire_world_id(local: i64) -> i64 {
    WIRE_WORLD_ID_OFFSET.saturating_add(local).saturating_neg()
}

/// The answers of the login and world-entry steps, each the one the client's 120 s stage clock
/// waits on (data/telemetry.yaml `replies`), by name: what `timeouts.hold_answer` may hold.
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
