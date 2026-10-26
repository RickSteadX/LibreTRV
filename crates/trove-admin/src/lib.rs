//! Admin RPC protocol shared by troved and trovectl: newline-delimited JSON over a Unix socket.
//!
//! One request per line, `{"id": 1, "method": "account.deny", "params": {"account": 3}}`, and
//! one response per line in request order, `{"id": 1, "result": ...}` or
//! `{"id": 1, "error": {"code": 1, "message": "..."}}`. Lines are at most [`MAX_LINE_BYTES`].
//!
//! - [`Request`] has one variant per method with typed, validated parameters; [`results`] holds
//!   the result types and [`AdminError`] the error codes.
//! - [`serve`] runs the endpoint for an [`AdminBackend`] (implemented by troved). The caller's
//!   identity ([`Actor`]) comes from `SO_PEERCRED`, never from the request, and an
//!   [`AccessPolicy`] decides who may use it. [`bind_admin_socket`] creates the socket with mode
//!   0660 and the admin group.
//! - [`AdminClient`] is the client side, used by trovectl.
//! - The `puppet.*` methods drive puppets, players troved runs itself for tests
//!   ([`PuppetAction`]).
//!
//! Glyph account ids travel only inside `account.allow` requests ([`GlyphAccountId`] masks
//! itself in `Debug` and `Display`); results carry masked forms. Nothing in this crate logs
//! request parameters or results.

#![warn(missing_docs)]

pub mod access;
pub mod client;
pub mod request;
pub mod results;
pub mod server;
pub mod types;
pub mod wire;

pub use access::{Access, AccessPolicy};
pub use client::{AdminClient, ClientError};
pub use request::{
    AUDIT_TAIL_MAX, AccountAllowParams, AccountParams, AccountResetProfileParams,
    AllowPendingParams, AuditTailParams, GEAR_LEVEL_MAX, GEM_LEVEL_MAX, GEM_TIER_MAX, GRANT_MAX,
    GearGrantParams, GemGrantParams, ImportApplyParams, ImportSkipParams, InventoryGrantParams,
    InventoryRemoveParams, METHODS, PUPPET_ATTACK_MAX_SECONDS, PUPPET_ATTACK_MIN_SECONDS,
    PUPPET_COORDINATE_MAX, PUPPET_SPAWN_MAX, PUPPET_WANDER_MAX, PuppetActParams, PuppetAction,
    PuppetAddParams, PuppetParams, RARITY_MAX, Request, WORLD_TIER_MAX, WorldAssignParams,
    WorldCreateParams, WorldParams, WorldProtectParams, WorldProtectionParams, WorldPvpParams,
    WorldResetParams, WorldTpParams, WorldUnprotectParams,
};
pub use server::{
    Actor, AdminBackend, DEFAULT_SOCKET_PATH, SOCKET_MODE, bind_admin_socket, serve, to_result,
};
pub use types::{
    Aabb, AccountId, AccountRef, AreaId, ChatChannel, ChatText, ClassName, ContainerName,
    DisplayName, Emote, EntityRef, GlyphAccountId, ImportState, InvalidValue, MAX_CHAT_CHARS,
    MAX_CLASS_NAME_CHARS, MAX_MOB_NAME_CHARS, MAX_PREFAB_CHARS, MAX_STYLE_CHARS, MergeMode,
    MobName, PendingToken, PrefabPath, StyleName, Timestamp, WorldId, WorldKind, WorldName,
    WorldRef,
};
pub use wire::{AdminError, MAX_LINE_BYTES, Response};
