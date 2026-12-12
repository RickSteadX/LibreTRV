//! The world change: what the old world connection and the AS send when a player goes from one
//! world to another, in the official order (docs/research/w1-world-change-and-atlas.md sections 1,
//! 2 and 6; docs/flows.md section 7).
//!
//! ```text
//! old world:  WORLD_TRANSFER {0: 3, 3: old kind, 4: new kind, 6: the new world's portal key}
//!             then the map-data and world connections close
//! AS:         NM_CHANNEL_LEFT $Channel_World#<old>                                  (one frame)
//!             NM_CHANNEL_LEFT $Channel_Say#<old>, CHANNEL_JOIN $Channel_World#<new>,
//!             CHANNEL_JOIN $Channel_Say#<new>, NM_WORLD_INFO <new>                  (one frame)
//! client:     the world login of docs/flows.md section 2, with the session's AUTH_RESP1 token
//! ```
//!
//! A refused change is `NM_WORLD_INFO {0: code}` on the AS alone, the old world kept.

use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_store::WorldKind;

use super::auth::{
    SAY_CHANNEL, WORLD_CHANNEL, WorldInfo, channel_joined, net_nm, world_channel_name, world_info,
};
use super::world_kind_number;

/// `WORLD_TRANSFER` field 0 of a world change, 3 in S1's portal trip (OBSERVED); the client keeps
/// the transfer's fields for its loading screen when field 0 is 3 or 6 (FACT `FUN_140440ed0`).
pub const TRANSFER_KIND: u32 = 3;

/// How long after `WORLD_TRANSFER` the AS sends the channels and the new `NM_WORLD_INFO`: 1.33 s
/// in S1, once the server had closed the old world's connections at 0.29 and 0.35 s (OBSERVED,
/// w1 section 1).
pub const WORLD_INFO_AFTER_TRANSFER: Duration = Duration::from_millis(1_330);

/// `NM_WORLD_INFO` field 0 of a refusal: the world was not found, `$WorldNotFound` (FACT, the
/// receive handler `FUN_1404406a0`, w1 section 6).
pub const WORLD_NOT_FOUND: i32 = 5;

/// `NM_WORLD_INFO` field 0 of a refusal: the world is full, `$WorldFullError` (FACT, as
/// [`WORLD_NOT_FOUND`]).
pub const WORLD_FULL: i32 = 1;

/// `NM_WORLD_INFO` field 0 of a refusal: access denied, `$WorldAccessDenied` (FACT, as
/// [`WORLD_NOT_FOUND`]).
pub const WORLD_ACCESS_DENIED: i32 = 2;

/// `NM_WORLD_INFO` field 0 of a refusal: the player is blocked from the world,
/// `$WorldAccessDenied_Blocked`, "You have been specifically blocked from entering this world."
/// (FACT, as [`WORLD_NOT_FOUND`]): a club's world whose club blocked it.
pub const WORLD_BLOCKED: i32 = 8;

/// `NM_WORLD_INFO` field 0 of a refusal: the world's requirements are not met,
/// `$WorldAccessDenied_RequirementsNotMet` (FACT, as [`WORLD_NOT_FOUND`]): a join of a tier above
/// the player's power rank.
pub const WORLD_REQUIREMENTS_NOT_MET: i32 = 9;

/// `NM_WORLD_INFO` field 0 of a refusal: too many worlds made too soon,
/// `$WorldAccessDenied_Throttled_Minutes`, its minutes the own 0x2F0's wait (FACT, as
/// [`WORLD_NOT_FOUND`]; gap-2-6 §4.1): a cave the throttle does not let a player make.
pub const WORLD_THROTTLED: i32 = 11;

/// `WORLD_TRANSFER` field 2 of a change into the geode hub: 1 (OBSERVED, the 2026-11 sweep's
/// join from an adventure world; INFERRED the atlas item's f28, which its `SD_JOIN_WORLD` f5
/// carries too).
pub const TRANSFER_GEODE_HUB: i32 = 1;

/// `WORLD_TRANSFER` field 1 of a change out of the geode hub: 1 (OBSERVED, the new-account
/// capture's one change from the geode hub to the hub, 2026-11-28; INFERRED the old world's mark
/// as field 2 is the new one's).
pub const TRANSFER_FROM_GEODE_HUB: i32 = 1;

/// The geode hub's portal key, which its `WORLD_TRANSFER` names (OBSERVED, as
/// [`TRANSFER_GEODE_HUB`]).
pub const GEODE_PORTAL_KEY: &str = "geode_hub";

/// `WORLD_TRANSFER {0: 3, 3: old kind, 4: new kind, 6: portal key}` on the old world connection:
/// the world kinds as `NM_WORLD_INFO` field 4 names them, 10 the hub and 12 an adventure world, and
/// the new world's portal key, its `WORLD_DATA` f10 (OBSERVED, S1's portal trip; fields 1, 2 and 5
/// left out, as there); into the geode universe (the geode hub and its caves, [`geode_universe`])
/// field 2 is [`TRANSFER_GEODE_HUB`] and out of it field 1 is [`TRANSFER_FROM_GEODE_HUB`], both
/// between the geode hub and a cave (OBSERVED); out of a tutorial world, kind 0, field 3 is left
/// out (OBSERVED, `world_kind_number`).
#[must_use]
pub fn world_transfer(from: WorldKind, to: WorldKind, portal_key: &str) -> RawMessage {
    wire::WorldTransfer {
        unknown_0: Some(TRANSFER_KIND),
        unknown_1: geode_universe(from).then_some(TRANSFER_FROM_GEODE_HUB),
        unknown_2: geode_universe(to).then_some(TRANSFER_GEODE_HUB),
        from_world_kind: world_kind_number(from),
        to_world_kind: world_kind_number(to),
        portal_key: portal_key.to_owned(),
        ..wire::WorldTransfer::default()
    }
    .to_raw()
}

/// Whether `kind` is of the geode universe, which `WORLD_TRANSFER` f1 and f2 name: the geode hub
/// and its caves (OBSERVED: `{0: 3, 1: 1, 2: 1, 3: 10, 4: 16}` into a cave, the same f1 and f2
/// back; data/geode/world.yaml `wire.transfer`).
#[must_use]
pub fn geode_universe(kind: WorldKind) -> bool {
    matches!(kind, WorldKind::GeodeHub | WorldKind::GeodeCave)
}

/// A chat channel the server takes the client out of: `NM_CHANNEL_LEFT {0: "<class>#<world id>"}`
/// in `NET_NM` (OBSERVED, w1 section 1).
#[must_use]
pub fn channel_left(connection: u64, class: &str, world_id: i64) -> RawMessage {
    net_nm(
        connection,
        wire::NmChannelLeft {
            channel_name: world_channel_name(class, world_id),
            ..wire::NmChannelLeft::default()
        },
    )
}

/// What the AS sends once a world change's transfer went out, frame by frame, as S1's AS did
/// (OBSERVED, w1 section 1, step 7): the old world's channel left, then the old say channel left,
/// the new world's two channels joined (`muted`: the player is muted in the world and the say
/// channel, [`muted_flag`](super::muted_flag)) and the new world assignment.
#[must_use]
pub fn world_change_notices(
    connection: u64,
    old_world_id: i64,
    new: &WorldInfo,
    muted: [bool; 2],
) -> Vec<Vec<RawMessage>> {
    vec![
        vec![channel_left(connection, WORLD_CHANNEL, old_world_id)],
        vec![
            channel_left(connection, SAY_CHANNEL, old_world_id),
            channel_joined(connection, WORLD_CHANNEL, new.world_id, muted[0]),
            channel_joined(connection, SAY_CHANNEL, new.world_id, muted[1]),
            net_nm(connection, world_info(new)),
        ],
    ]
}

/// A refused world change: `NM_WORLD_INFO {0: code}` in `NET_NM`, which the client shows as the
/// code's text and connects nowhere (FACT `FUN_1404406a0`, w1 section 6; the official server never
/// refused in a capture, so the rest of the form is ours: no other field).
#[must_use]
pub fn world_change_refused(connection: u64, code: i32) -> RawMessage {
    net_nm(
        connection,
        wire::NmWorldInfo {
            unknown_0: Some(code),
            ..wire::NmWorldInfo::default()
        },
    )
}
