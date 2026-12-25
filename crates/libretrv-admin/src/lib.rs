//! Admin RPC protocol shared by trvd and trvctl: newline-delimited JSON over a Unix socket.

#![warn(missing_docs)]

pub mod access;
pub mod bench;
pub mod client;
pub mod grants;
pub mod http;
pub mod operations;
pub mod request;
pub mod results;
pub mod server;
pub mod types;
pub mod wire;

pub use access::{Access, AccessPolicy, MODERATOR_METHODS, Role};
pub use bench::{
    BENCH_MINUTES_MAX, BENCH_PLAYERS_MAX, BENCH_SECONDS_MAX, BenchActivity, BenchSetParams,
    BenchShowParams, BenchStatus, BenchVerdict, BenchWindow,
};
pub use client::{AdminClient, ClientError};
pub use grants::{
    GearType, GemAbility, GemElement, GemShorthand, GemSize, MAX_GEM_ABILITY_CHARS, RARITY_NAMES,
    StatGiven, StatName, parse_rarity,
};
pub use request::{
    AUDIT_TAIL_MAX, AccountAllowParams, AccountCollectionsParams, AccountParams,
    AccountPrivilegeParams, AccountResetProfileParams, AllowPendingParams, AuditTailParams,
    CLASS_LEVEL_MAX, CollectionListParams, CollectionParams, CollectionsMode,
    CornerstoneImportParams, GEAR_LEVEL_MAX, GEM_LEVEL_MAX, GEM_TIER_MAX, GIVEN_STATS_MAX,
    GRANT_MAX, GearGrantParams, GearRestatParams, GemGrantParams, ITEM_SEARCH_MAX,
    ImportApplyParams, ImportSkipParams, InventoryGrantParams, InventoryRemoveParams,
    ItemSearchKind, ItemSearchParams, KIT_NAME_MAX, LevelSetParams, MASTERY_GRANT_MAX,
    MASTERY_LEVEL_MAX, METHODS, MOB_KILL_REACH, MOB_SPAWN_MAX, MasteryGrantParams,
    MasterySetParams, MasteryTrackName, MobKillParams, MobSpawnParams, MobTitanParams,
    PUPPET_ATTACK_MAX_SECONDS, PUPPET_ATTACK_MIN_SECONDS, PUPPET_COORDINATE_MAX, PUPPET_SPAWN_MAX,
    PUPPET_WANDER_MAX, PrivilegeName, ProgressionAction, ProgressionSetParams, PuppetActParams,
    PuppetAction, PuppetAddParams, PuppetParams, RARITY_MAX, Request, SubclassSetParams,
    TowerRunParams, WORLD_TIER_MAX, WorldAssignParams, WorldCreateParams, WorldDungeonPlaceParams,
    WorldParams, WorldPlaceObjectParams, WorldProtectParams, WorldProtectionParams, WorldPvpParams,
    WorldRegenParams, WorldResetParams, WorldTpParams, WorldUnprotectParams, WorldZoneParams,
    XP_GRANT_MAX, XpGrantParams,
};
pub use request::{
    AdventureParams, BadgesGrantParams, BoardsClearParams, BoardsShowParams, ClaimsGrantParams,
    CurrencyName, MetricsSetParams, StoreGrantParams, WALLET_GRANT_MAX, WalletGrantParams,
};
pub use request::{
    AuthSessionsParams, AuthSignupParams, CODE_DAYS_MAX, INVITE_NOTE_MAX, INVITE_USES_MAX,
    InviteCreateParams, InviteRevokeParams, SetupCodeParams, SignupMode,
};
pub use request::{
    BanParams, KickParams, KickTo, LockParams, MotdParams, MuteChannelName, MuteParams,
    ReportResolveParams, ReportsListParams, SANCTION_MINUTES_MAX, SANCTION_REASON_MAX,
    SHUTDOWN_SECONDS_DEFAULT, SHUTDOWN_SECONDS_MAX, ServerSayParams, ShutdownParams,
};
pub use request::{CHALLENGE_MINUTES_MAX, ChallengeStartParams, GoldenThreadParams};
pub use request::{
    ClubIdParams, ClubParams, ClubRestoreParams, CraftingSkillParams, GARDEN_AGE_MAX,
    GardenAgeParams,
};
pub use request::{
    DAILY_FILLS_MAX, DAILY_STARS_MAX, DailySetParams, LOGIN_DAY_MAX, RESTED_MINUTES_MAX,
    RestedSetParams, TOME_CHARGE_MAX, TomeSetParams,
};
pub use request::{
    DeniedListParams, DenyParams, NOTE_TEXT_MAX, NoteParams, PlayerCommandParams, UndenyParams,
    check_network,
};
pub use request::{LISTING_ID_CHARS, ListingStateName, MarketCancelParams, MarketListParams};
pub use request::{NAME_COLOUR_DAYS_MAX, TitlesGrantParams};
pub use request::{PVP_KILLS_MAX, PVP_MINUTES_MAX, PvpOpenParams};
pub use request::{RECLAIM_DAYS_DEFAULT, RECLAIM_DAYS_MIN, ReclaimParams, RenameParams};
pub use request::{
    TelemetryExportParams, TelemetryReportParams, TelemetrySection, TelemetryWindow,
};
pub use server::{
    Actor, AdminBackend, DEFAULT_MOD_SOCKET_PATH, DEFAULT_SOCKET_PATH, SOCKET_MODE,
    bind_admin_socket, serve, to_result,
};
pub use types::{
    Aabb, AccountId, AccountRef, AreaId, ChatChannel, ChatText, ClassName, CollectableKey,
    CollectionKindName, ContainerName, DisplayName, Emote, EntityRef, GlyphAccountId, ImportState,
    InvalidValue, ItemQuery, MAX_CHAT_CHARS, MAX_CLASS_NAME_CHARS, MAX_COLLECTABLE_KEY_CHARS,
    MAX_ITEM_QUERY_CHARS, MAX_MOB_NAME_CHARS, MAX_PREFAB_CHARS, MAX_STYLE_CHARS, MergeMode,
    MobName, MobRole, PendingToken, PrefabPath, StyleName, Timestamp, TowerDifficulty, WorldId,
    WorldKind, WorldName, WorldRef,
};
pub use wire::{AdminError, MAX_LINE_BYTES, Response};
