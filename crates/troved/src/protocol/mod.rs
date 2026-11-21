//! Every wire choice troved makes, in one place, with where it comes from.
//!
//! The message set, type ids and field numbers come from the schema set `exe-103-457` (generated
//! types in `trove_codec::generated::exe_103_457`): every type the 103-457 exe registers, with the
//! field kinds read from the exe, and the names and notes of `p1-103-455`, which is prior art P1's
//! client-side view (docs/research/p1-message-layer.md) corrected by the S1 capture of an official
//! session of build STABLE-103-455-A-339046 (docs/research/s2b-s7a-login-anatomy.md for the logins,
//! docs/research/s1-gameplay-messages.md for the game). Each function says where its form comes
//! from:
//!
//! - **OBSERVED**: the official server sent this form in S1 (the cited section).
//! - **P1**: the form follows directly from what P1 checks (the cited section of
//!   p1-message-layer.md).
//! - **INFERRED**: chosen here to fit what S1 and P1 show where they say nothing more.
//! - **PROVISIONAL**: a placeholder until a capture or spike S4 shows the official form; the
//!   spike that settles it is named. Change these here, and only here.
//!
//! `docs/flows.md` walks through the whole conversation with trove-client, both sides, and lists
//! what S4 must check.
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
//! | A world troved lays out itself gets its own `WORLD_DATA` ([`world_data`]): the world definition built from the layout trove-world generates its ground from, every field troved does not model at the client's default; the hub keeps the captured one | `protocol::world_data` (docs/worlds-plan.md W7) | FACT classes and layout (w2 sections 1 to 5); OBSERVED forms |
//! | The map-data connection answers with the ack-ack at once and sends its map data [`MAP_DATA_AFTER_WORLD_DATA`] after the world connection has sent `WORLD_DATA` | `world::mapdata`, `sessions` | OBSERVED order (s2b-s7a section 4.1); the delay is INFERRED |
//! | The map-data connection stays open until the world connection ends | [`MAP_DATA_LIFETIME`] | OBSERVED (s1-capture-results section 4.1) |
//! | `NET_KEEPALIVE` every `timeouts.keepalive` (2 s) on the AS only, and an answer to every [`auth_ping_answer`]; none on world or map data; map data gets [`mapdata_ping`] instead | `auth`, `world::mapdata`, config | OBSERVED (s1-capture-results section 4.2) |
//! | No client-silence limit by default (`timeouts.idle` 0) | config | INFERRED: the real client is never silent for long, but a limit would only add a way to lose it |
//! | Dead peers are found by the transport: troved's own writes, `TCP_USER_TIMEOUT` and `SO_KEEPALIVE` after `timeouts.dead_peer` | `net` (`tune_socket`) | INFERRED: what replaces the silence limit (docs/flows.md section 1, step 11) |
//! | A send the client takes no data of for `timeouts.idle` (60 s when off) closes the connection | `net` (`Conn::send`) | INFERRED: a client that stops reading is as lost as a silent one |
//! | Before login, a frame above `limits.max_login_frame` ([`DEFAULT_MAX_LOGIN_FRAME`]) closes the connection unparsed | `net` (`Conn::recv`) | INFERRED: what a login holds; the largest client body in S1 was 1,424 bytes |
//! | Messages are parsed within [`PRE_AUTH_LIMITS`] until the connection's login, within [`IN_GAME_LIMITS`] after; after the login a message whose fields do not parse is skipped, not counted as an anomaly | `net` (`Conn::recv`), typed decoding in `auth` and `world` | INFERRED; S1's client sends messages a codec may not read (s1-gameplay-messages section 8) |
//! | What the server sends during a world entry: the official entry, cut from a capture without the own entity, its parts held as the schema set's structs where it has them, troved's ids put in and the player's own entity built | [`crate::HubEntry`] | OBSERVED: S1's entry (s2b-s7a sections 4 and 5), with which the real client enters since S4 |
//! | Players appear on the world's spawn block as trove-world gives it (the hub's: 63, 85, 64) | `world` | OBSERVED for the hub (s1-gameplay-messages section 3.4); trove-world's terrain otherwise |
//! | Entity ids come from trove-world's one counter for the whole process ([`trove_world::EntityIds`]): a player's and those its own entity embeds handed out at the world login, a placed object's the first time trove-world shows it to a player, a mob's and its ability's at its birth, and a class switch's new entities' when the world host makes them | `server`, trove-world `PlayerSeed::entity`, `ObjectView::entity`, `Registry::spawn_mobs`, `Registry::next_entity_id` | INFERRED: unique across worlds, known to the entry content |
//! | The world's id on the wire is negative ([`wire_world_id`]) | `world` | OBSERVED sign; the value is INFERRED |
//! | `MovementUpdate` ([`crate::world::net_event::movement_update`]) goes through trove-world, which applies its interest radius; the mover gets [`confirm_event`], the others [`transform_update`] | `world::game`, `world::host` | OBSERVED forms (s1-gameplay-messages section 3) |
//! | A player's outbox holds 512 frames and 1 MiB; past half, messages wait and go out joined, and only a client that stopped reading loses movement, then its connection | `world::host` | ours |
//! | `WORLD_NET_EVENT` `SetClass` switches the class and is answered with [`class_switch_reply`]; the game actions (ping, jumps, facing, conveyances, interactions) are answered and relayed with the builders of the section "Game actions" below; any other event is logged by name and parameter kinds and ignored, the connection kept | `world::game`, `world::actions` | OBSERVED (s1-gameplay-messages section 4, s7-net-events) |
//! | The store's events of component 0xA6 are answered by `crate::world::shop` with the builders of the section "The store": the catalogue's books (`crate::world::content::Catalog`): the class page troved builds from its class table at 0 credits (`crate::world::content::ClassPage`), data/store.yaml's products on the Gems, Crystal, Dragons, More, Style, New and Unlocks tabs, an empty book for other categories; the payment methods, a class purchase answered as the class coin's grant, anything else refused in S1's form; the account's wallet in the own 0xA6 (fields 1 and 2) at the entry and in an own update at each change; the own update after a class switch or purchase is a built player's class rebuilt by the builder | `world::game`, `world::shop` | OBSERVED forms (docs/research/showcase-store.md); the book's classes FACT; the purchase of a class INFERRED from the coin's grant |
//! | The client's class number names a class through one table, [`crate::world::classes::ClassNumbering`]; a number outside it is refused | `world::classes` | OBSERVED: the exe's class enum, 18 classes |
//! | Players arrive as [`player_full_data_of`] with the entity the hub entry builds for the others ([`crate::HubEntry::others_entity`]: the player's own entity less what only its owner gets), and leave as [`player_removed`]; the others learn of a class switch through an [`entity_update`] of the components it builds for them ([`crate::HubEntry::class_change_components`]), never a `SetClass` | `world::host` | OBSERVED messages (s1-gameplay-messages sections 4.3 and 5); the entities inside are INFERRED |
//! | A chat line (`SD_SEND_CHAT`) starting with `!` from an account in `admin.chat_accounts` is an admin command, answered with a [`system_line`] on the AS; every other line, a `!` line of anyone else included, is relayed as a [`player_line`] to the players who hear its channel (its world's say or world channel, or a global channel of the same language) and echoed to the speaker | `auth`, `chat` | the system line's and the player line's forms OBSERVED (s2b-s7a section 2.5, s7-spawn-and-chat section 6.2); the commands are ours |
//! | `!spawn` brings a mob of the data's roster (data/mobs.yaml) into being for every player of the admin's world as a form-A [`object_spawn`] whose override list troved builds over the mob's own prefab ([`crate::world::content::MobCatalog`], docs/refactor.md step 4.2), then [`object_activation`] [`ACTIVATION_DELAY`] later; a player who enters later gets both after the players present; `!despawn` sends [`object_despawn`]. Where the mobs stand, their ids, what they do after their birth and every hit, a player's and a mob's, are trove-world's decisions (docs/refactor.md step 5.2), which `world::host` encodes with the builders of "Mobs and combat" below | `chat`, `world::host`, trove-world `Registry::spawn_mobs`, `Registry::strike`, `Registry::tick` | OBSERVED forms, values and timing (s7-spawn-and-chat sections 3 to 5, s7-mob-assets section 5.4); that the mobs S1 did not show take the same overrides is INFERRED |
//!
//! A player's containers go out with its own entity as the model holds them, and each change as a
//! delta of the slots it changed ([`container_body`], [`inventory_update`]; the `inventory`
//! module's docs say what each form is and where it comes from). Its stats go out the same way:
//! the sheet trove-world keeps in its own entity's 0x0E, each change as a delta of the modifiers
//! it changed ([`stats_body`], [`stats_delta`]; the `stats` module's docs).
//!
//! What this server never does: send `WORLD_XC_CHALLENGE` (docs/03 §2.5), invent a type id the
//! schema does not have. Known gaps, documented instead of filled:
//!
//! - **Cornerstones have their plots and the claim on the wire** (the `cornerstones` module).
//!   The rest, the slots and saving, is trove-world's, reachable through
//!   [`crate::world::ops::WorldOps`] (docs/flows.md section 8).
//! - **Entities come from troved's builder.** The own player's `WORLD_LOCAL_PLAYER_LOADED` field
//!   2 and the other players' entities are built by troved (`crate::world::content::PlayerBuilder`)
//!   into the hub entry (`crate::world::content::HubEntry`), not taken from a capture.
//!
//! The builders are grouped by connection phase: the AS (the `auth` module), the world login
//! (`world_login`), the world data (`world_data`), the map-data connection (`mapdata`), entities
//! and their updates (`entities`), the plots (`cornerstones`), a player's containers
//! (`inventory`), net events (`events`), the forms of class abilities (`abilities`), the store
//! (`store`) and a player's craft (`crafting`). Every one of them is re-exported here. How
//! troved's own clients (the puppets) and its tests read the messages these builders make is
//! [`crate::reading`], this module's counterpart.

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, ParseLimits, RawMessage};

mod abilities;
mod auth;
mod boards;
mod claims;
mod cornerstones;
mod crafting;
mod daily_bonus;
mod entities;
mod events;
mod inventory;
mod loot;
mod mapdata;
mod metrics;
mod new_player;
mod quests;
mod star_bar;
mod stats;
mod store;
mod tomes;
mod travel;
mod world_data;
mod world_login;

pub(crate) use abilities::FUEL_COMPONENT;
pub use abilities::{
    AbilityEntitySpawn, Allegiance, CooldownChange, CooldownEntry, DEFAULT_MODIFIER_FLAGS,
    EffectAdd, EffectChange, EffectMap, EffectMapChange, EffectRefresh, InheritedStats, Model,
    ModifierEntry, PLAYER_TEAM, ability_entity_spawn, cooldowns_delta, cooldowns_update,
    effect_damage_received, effect_refresh_rpc, effects_delta, effects_update, mob_ai_flags,
    modifier_entry, modifiers_delta, modifiers_update, nothing_dealt, on_damage_modified,
    set_combat_energy_local, set_hit_invincibility, slot_touch,
};
pub use abilities::{FuelEntry, fuel_body, fuel_update, on_fuel_changed};
pub use auth::{
    AUTH_PING_STEP, CLUSTER_NAME, GLOBAL_CHANNEL, GLOBAL_CHANNEL_PREFIX, INFO_CHANNEL,
    LoginNotices, MAX_CHANNEL_NAME, PLAYER_LINE_KIND, REQUEST_NAME_VALUE, RESP2_TOKEN_MIN,
    SAY_CHANNEL, SYSTEM_LINE_KIND, WORLD_CHANNEL, WORLD_INFO_FIELD_3, WORLD_INFO_FIELD_7,
    WORLD_INFO_HUB_FIELD_6, WorldInfo, account_name, auth_handshake_accepted,
    auth_handshake_rejected, auth_ping_answer, auth_resp1, auth_resp2, global_channel_joined,
    keepalive, login_notices, logout_reason, net_nm, player_line, system_line, world_address,
    world_channel_name, world_info, world_kind_number, world_line,
};
pub use boards::{
    BOARD_OK, BOARD_THROTTLED, BOARD_UNAVAILABLE, BoardRow, CONTESTS_COMPONENT, ContestTier,
    LEADERBOARDS_COMPONENT, board_entries, board_favorites_body, board_favorites_delta,
    contests_body,
};
pub use claims::{
    ADHOC_CLASS, CLAIMS_COMPONENT, GIFT_TEXTS, PURCHASE_TEXT, adhoc_element, claim_all_answer,
    claim_answer, claim_element, claim_id, claims_body, claims_delta, claims_update, delta_update,
    seen_answer,
};
pub use cornerstones::{
    CORNERSTONES_COMPONENT, HeldCornerstones, PLOT_COMPONENT, PLOT_PREFAB, PlotInfo,
    SIGN_COMPONENT, SlotAnswer, chunk_lit, claim_effects, cornerstones_body, owner_damage,
    owner_update, plot_damage, plot_spawn, plot_update, ready_lights, slot_answer,
};
pub use crafting::{
    CRAFTING_COMPLETE, CRAFTING_COMPONENT, CraftingChange, crafting_body, crafting_complete,
    crafting_update, random_collectable, recipe_learnt, recipe_unlock_fail, station_spawn,
};
pub use daily_bonus::{DAILY_BONUS_SERVICE, daily_bonus_body, login_bonus};
pub use entities::BOAT_KIND;
pub use entities::bullet_turned;
pub(crate) use entities::walk_slow;
pub use entities::{
    ACTIVATION_DELAY, ALLY_TAG, BulletSpawn, CLASS_COMPONENT, COLLISION_MASK, CONVEYANCE_COMPONENT,
    CONVEYANCE_HIDE_REASON, DEAD_COLLISION_MASK, DEAD_HIDE_MASK, EQUIPMENT_COMPONENT,
    HEALTH_COMPONENT, MOB_MOTION_COMPONENT, MOB_STATES, MOB_TEAM, MobState, ON_FOOT,
    QUICK_SLOT_COMPONENT, RESPAWN_GROUND_KIND, TRANSFORM_COMPONENT, TURRET_IDLE, TURRET_SHOOT,
    WINGS_KIND, WINGS_SLOT, alive_update, ally_activation, ally_pace, ally_spawn,
    build_mode_update, bullet_spawn_of, cell_origin, conveyance_body, conveyance_component,
    conveyance_kind, conveyance_update, death_save_update, death_update, entity_update,
    facing_update, ground_update, health_component, health_update, hide_mask_component,
    hide_mask_update, input_update, liquid_update, locomotion_state, minion_target, mob_awoke,
    mob_cast, mob_locomotion, mob_motion_component, mob_pace, mob_position, mob_state,
    mob_state_of, mob_transform_component, object_activation, object_despawn, object_spawn,
    placed_object_position, placed_object_spawn, placed_object_spawn_with, placed_object_yaw,
    player_full_data_of, player_removed, predicted_spawn_of, prop_spawn, respawn_gate_closed,
    respawn_gate_open, scale_update, slot_hide_component, slot_hide_update, transform_component,
    transform_update, walker_state, yaw_quaternion, zlib_unfinished,
};
pub use entities::{NO_RIDE_REASON, no_ride_update};
pub use entities::{lock_update, loot_item_spawn, open_portal_spawn, vault_spawn};
pub use events::add_external_velocity;
pub use events::{
    COMBAT_TEXT_COMPONENT_ID, CombatText, DYING_EFFECTS_COMPONENT_ID, EMOTES, FISHING_COMPONENT_ID,
    HEALTH_COMPONENT_ID, HitKind, MASTERY_NO_SOURCE, WORLD_SERVICE_ENTITY, WORLD_TIME_SYNC_PERIOD,
    ally_motion, apply_level_up_effects, begin_interaction, cancel_fishing, cancel_interaction,
    class_switch_reply, completed_badge, confirm_event, cooldown_complete, damage_received,
    end_interaction, floor_set_completed, grant_experience, jump_begin_relay, jump_end_relay,
    mastery_experience, mastery_level_up, mob_attack, mob_motion, net_event_message,
    on_damage_dealt, on_death_save, on_player_death, on_player_resurrect, parts_lost, ping_answer,
    play_dying_effects, player_dying_effects, privilege_event, queue_combat_text, rotation_local,
    set_health_local, set_velocity, show_death_ui, start_emote, teleport_to, wings_movement,
    world_time_sync,
};
pub use events::{
    COOLDOWN_SOUND, apply_effects, box_consumed, buy_back_failed, deconstruct_failed,
    leap_velocity, lockbox_opened, lockbox_refused, upgrade_finished,
};
pub use events::{active_interactable, aim_direction, dash_aim, dash_leap};
pub use inventory::{
    DECONSTRUCTED, KARMA, LookDelta, SlotOverrides, bought_update, chest_spawn, chest_update,
    container_body, container_body_with, container_delta, container_delta_with, container_wire,
    deconstructed_body, deconstructed_update, empty_slot, equipment_change, inventory_update,
    karma_body, lockbox_update, quick_slots_body, service_inventory, slot_value,
    stored_item_update,
};
pub use loot::{
    LOOT_KIND_BYTE, QUEUED_TEXT, QUEUED_TEXT_COMPONENT_ID, loot_cube_collected, loot_cube_spawn,
    queued_text,
};
pub use mapdata::{
    CellOverride, MAP_DATA_AFTER_WORLD_DATA, MAP_DATA_LIFETIME, MAPDATA_FIRST_PING,
    MAPDATA_PING_PERIOD, MapDataLifetime, block_change, block_change_with, block_damage,
    column_manifest, column_owner, encoded_column, encoded_column_with, map_column, mapdata_ping,
    override_lists, plant_stage, zone_state,
};
pub use metrics::{
    METRICS_COMPONENT, SOULS_COMPONENT, metrics_body, metrics_delta, souls_body, souls_delta,
};
pub use new_player::{LOGIN_REWARDS_COMPONENT, LoginDays, login_rewards_body, login_rewards_delta};
pub use quests::{quest_change, quest_spawn};
pub use star_bar::{
    STAR_BAR_COMPONENT, STAR_BAR_FILLS, STAR_BAR_GOAL, StarBarShown, star_bar_body,
    star_bar_filled, star_bar_update,
};
pub use stats::{
    NO_SOURCE, STATS_WIRE, map_entry, modifier_obj, stats_body, stats_delta, stats_delta_sourced,
    stats_update, stats_update_sourced,
};
pub use store::{
    ABILITY_BAR_COMPONENT, BONUS_COMPONENT_ID, GRANT_COMPLETE_STATUS, GRANT_CONTAINER_ID,
    STORE_COMPONENT, STORE_COMPONENT_ID, class_grant_reply, deal_update, deals_expirations,
    entitlements_body, grant_complete, item_rpc_reply, patron_level_change, payment_methods,
    product_book_response, product_loaded, purchase_update, scheduled_event, store_event,
    wallet_body, wallet_update,
};
pub use tomes::{TOMES_COMPONENT, Tomes, tome_filled, tome_nag, tomes_body, tomes_delta};
pub use travel::{
    TRANSFER_KIND, WORLD_ACCESS_DENIED, WORLD_FULL, WORLD_INFO_AFTER_TRANSFER, WORLD_NOT_FOUND,
    WORLD_REQUIREMENTS_NOT_MET, channel_left, world_change_notices, world_change_refused,
    world_transfer,
};
pub use world_data::{
    ADVENTURE_DISPLAY, ADVENTURE_MODE, HUB_MODE, NO_ZONE_LEVEL, RUN_SCENARIO, SCENARIO_CLASS,
    Scenario, TOWER_DISPLAY, TWO_LEVELS, WORLD_DEFINITION_CLASS, WorldDefinition, ZONE_CLASS, Zone,
    world_data,
};
pub use world_login::{
    PRE_CHALLENGE_FIELD_0, WORLD_LOGIN_REFUSED_CODE, post_login_ack_ack, world_handshake_accepted,
    world_handshake_rejected, world_login_finished, world_login_refused, world_pre_challenge,
};

/// Default `limits.max_login_frame`: the largest frame troved reads before a connection has
/// logged in, 256 KiB.
///
/// INFERRED. The login phase carries the handshake, then `AUTH_LOGIN` or `WORLD_LOGIN`: the Glyph
/// ticket XML plus a few fields. The ticket of docs/research/glyph-ticket-and-handoff.md section
/// 2.5 is under 1 KiB, and each `accountEntitlement` element adds about 330 bytes, so this fits
/// some 750 entitlements; the largest client body in S1 was 1,424 bytes. It bounds what an
/// unauthenticated client can make troved parse: parsing a payload of one-byte fields costs about
/// 50 times its size (measured: a 1 MiB frame, a few KiB on the wire when deflated, took 47 MiB).
pub const DEFAULT_MAX_LOGIN_FRAME: u32 = 256 * 1024;

/// How messages are parsed before a connection has logged in (the AS handshake, login and
/// follow-up, the world handshake and login, the map-data connection's first message):
/// trove-codec's strict preset, 64 fields per message counting nested ones, 4 levels of nesting
/// and 16 messages per frame, so one frame costs at most 48 KiB of field slots whatever its size.
///
/// INFERRED (trove-codec derives it from the schema's login messages). A real login that needs
/// more is refused as a malformed message.
pub const PRE_AUTH_LIMITS: ParseLimits = ParseLimits::PRE_AUTH;

/// How messages are parsed once a connection has logged in: 1024 fields per message counting
/// nested ones, 8 levels of nesting and 64 messages per frame. troved queues every message of a
/// frame, so one frame costs at most 64 × 1024 field slots (3 MiB), against about 48 MiB for a
/// 1 MiB frame without limits.
///
/// INFERRED: what the real client sends in game is small (net events of 31 to 73 bytes, pings;
/// s1-gameplay-messages section 3). A message over the limit counts as an anomaly.
pub const IN_GAME_LIMITS: ParseLimits = ParseLimits {
    max_fields: 1024,
    max_depth: 8,
    max_messages: 64,
};

/// `AUTH_LOGIN` or `WORLD_LOGIN` without the client constant (field 3 and field 4), which troved
/// never reads; any other message unchanged. troved decodes the logins only after this.
///
/// OBSERVED: one value in all five S1 logins, repeated in `SD_LOGIN_FOLLOWUP` (s2b-s7a sections
/// 2.2 and 7). Its original wire and width were lost to redaction, so the schema's `u64` is a
/// guess, and decoding it as one would refuse every login if the real value were negative or not
/// an integer at all. Left out, it cannot.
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

/// How far below zero troved's world ids start on the wire: local world `n` is `-(OFFSET + n)`.
///
/// INFERRED. S1's world ids are negative (-81498 for the hub, -82347 for an adventure world;
/// s2b-s7a section 3.2) and travel as zigzag; the client sends them back in `WORLD_CHANNEL_JOIN`
/// and finds them in the world's chat channel names. The offset keeps troved's ids in the same
/// range and away from -1, which `NM_WORLD_INFO` field 6 uses as a marker.
pub const WIRE_WORLD_ID_OFFSET: i64 = 80_000;

/// The id of local world `local` on the wire (module docs, [`WIRE_WORLD_ID_OFFSET`]).
#[must_use]
pub fn wire_world_id(local: i64) -> i64 {
    WIRE_WORLD_ID_OFFSET.saturating_add(local).saturating_neg()
}

/// Re-exported generated types of the schema set this build implements, so tests and tools use
/// the same ids as troved.
pub use trove_codec::generated::exe_103_457 as messages;

/// The schema set whose generated types troved is written against. A profile naming another
/// set is refused at startup: supporting it needs new generated types and a review of this
/// module.
pub const SCHEMA_SET: &str = "exe-103-457";

#[cfg(test)]
mod tests;
