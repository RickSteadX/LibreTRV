//! Admin requests: one [`Request`] variant per method, with typed parameters.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::grants::{GearType, GemAbility, GemElement, GemSize, StatGiven};
use crate::types::{
    Aabb, AccountRef, AreaId, ChatChannel, ChatText, ClassName, CollectableKey, CollectionKindName,
    ContainerName, DisplayName, Emote, EntityRef, GlyphAccountId, InvalidValue, ItemQuery,
    MergeMode, MobName, MobRole, PendingToken, PrefabPath, StyleName, TowerDifficulty, WorldKind,
    WorldName, WorldRef, check_free_text,
};
use crate::wire::AdminError;

/// Largest `n` accepted by `audit.tail`.
pub const AUDIT_TAIL_MAX: u32 = 10_000;

/// Most matches `item.search` returns; ours.
pub const ITEM_SEARCH_MAX: u32 = 500;

/// Largest distance from 0, in blocks, of a point in `puppet.act` (`goto`, `teleport`).
pub const PUPPET_COORDINATE_MAX: f32 = 1.0e6;

/// Shortest basic-attack hold of `puppet.act` `attack`, in seconds.
pub const PUPPET_ATTACK_MIN_SECONDS: f32 = 0.1;

/// Longest basic-attack hold of `puppet.act` `attack`, in seconds.
pub const PUPPET_ATTACK_MAX_SECONDS: f32 = 60.0;

/// Most mobs one `puppet.act` `spawn` places, as an admin's `!spawn`.
pub const PUPPET_SPAWN_MAX: u32 = 5;

/// Most mobs one `mob.spawn` brings, as `!spawn` (one per spawn offset beside the player).
pub const MOB_SPAWN_MAX: u32 = 5;

/// Largest radius of `puppet.act` `wander`, in blocks; ours.
pub const PUPPET_WANDER_MAX: f32 = 32.0;

/// Most items one `inventory.grant` gives; ours.
pub const GRANT_MAX: u32 = 1_000_000;

/// The highest rarity `gear.grant` takes: 31, Mystic5, the last of the exe's `KItemRarity`
/// (FACT, docs/research/gear-items.md section 2.2).
pub const RARITY_MAX: u32 = 31;

/// The highest level `gear.grant` takes: 5, the last a piece's upgrades reach (FACT,
/// docs/research/gear-items.md section 2.1).
pub const GEAR_LEVEL_MAX: u32 = 5;

/// The highest tier `gem.grant` takes: 999, the empowered slots' top (FACT, the install's
/// `gem_gemuserinfo`, docs/research/gear-items.md section 5.1). trvd takes only the tiers the
/// game has, 27 in 103-457.
pub const GEM_TIER_MAX: u32 = 999;

/// The highest level `gem.grant` takes; ours. trvd takes only up to the tier's highest, 3 to 35
/// in 103-457 (FACT, the install's `gem_upgradedata`).
pub const GEM_LEVEL_MAX: u32 = 100;

/// Most stats one `gear.grant` or `gem.grant` gives: a piece's primary, light and three
/// secondaries.
pub const GIVEN_STATS_MAX: usize = 5;

/// Most experience one `xp.grant` gives: more than takes a class from level 1 to the top
/// (12,119,650 in 103-457, libretrv-world's progress table); ours.
pub const XP_GRANT_MAX: u32 = 100_000_000;

/// The highest class level `level.set` takes: 30, the game's (FACT, the client's experience
/// table, libretrv-world's `progress::MAX_LEVEL`).
pub const CLASS_LEVEL_MAX: u32 = 30;

/// Most mastery experience one `mastery.grant` gives; ours.
pub const MASTERY_GRANT_MAX: u32 = 100_000_000;

/// The highest mastery level `mastery.set` takes: 1,000, the last of the 103-457 install's TRV
/// mastery track (FACT, `prefabs/meta/meta.binfab`); trvd takes only up to its track's.
pub const MASTERY_LEVEL_MAX: u32 = 1_000;

/// Most of a currency one `wallet.grant` gives or takes: a balance's top, the client's int that
/// holds it (FACT, the 0xA6 fields; libretrv-store's `BALANCE_MAX`).
pub const WALLET_GRANT_MAX: i64 = 2_147_483_647;

/// Most hours `garden.age` moves a garden back: a year.
pub const GARDEN_AGE_MAX: u32 = 8_760;

/// The stars and fills `daily.set` takes at most: the bar's goal, 0x148 f2's default, and the
/// day's five fills (FACT, the client and `prefabs/quest/questhistory`).
pub const DAILY_STARS_MAX: u32 = 50;
/// See [`DAILY_STARS_MAX`].
pub const DAILY_FILLS_MAX: u32 = 5;
/// The New Player day `daily.set` takes at most: the schedule's seven (FACT,
/// `prefabs/dailylogin/newplayer`).
pub const LOGIN_DAY_MAX: u32 = 7;

/// The charge `tome.set` takes at most: the largest tome's fill (FACT, the Nekonomicon's 0x284).
pub const TOME_CHARGE_MAX: u32 = 100_000;

/// The minutes `rested.set` takes at most (ours); trvd holds a pool to its full size.
pub const RESTED_MINUTES_MAX: u32 = 1_440;

/// The minutes a `challenge.start` run lasts at most: two hours (ours); trvd refuses more.
pub const CHALLENGE_MINUTES_MAX: u32 = 120;

/// The most kills a `pvp.open` match is played to.
pub const PVP_KILLS_MAX: u32 = 500;

/// The longest play of a `pvp.open` match, in minutes.
pub const PVP_MINUTES_MAX: u32 = 60;

/// Every method name, as it appears on the wire.
pub const METHODS: [&str; 145] = [
    "status",
    "server.metrics",
    "server.net",
    "telemetry.report",
    "telemetry.export",
    "account.list",
    "account.allow",
    "account.deny",
    "account.pending",
    "account.allow_pending",
    "account.reset_profile",
    "import.status",
    "import.arm",
    "import.cancel",
    "import.apply",
    "import.skip",
    "world.list",
    "world.create",
    "world.reset",
    "world.protect",
    "world.unprotect",
    "world.areas",
    "world.pvp",
    "world.protection",
    "world.assign",
    "world.tp",
    "world.zone",
    "world.dungeons",
    "world.dungeon_place",
    "world.place_object",
    "world.regen",
    "puppet.add",
    "puppet.list",
    "puppet.status",
    "puppet.act",
    "puppet.remove",
    "inventory.grant",
    "inventory.remove",
    "inventory.list",
    "gear.grant",
    "gear.restat",
    "gem.grant",
    "xp.grant",
    "level.set",
    "subclass.set",
    "progression.show",
    "progression.set",
    "mastery.grant",
    "mastery.set",
    "account.privilege",
    "account.collections",
    "wallet.grant",
    "store.grant",
    "claims.list",
    "claims.grant",
    "metrics.show",
    "metrics.set",
    "badges.list",
    "badges.grant",
    "titles.list",
    "titles.grant",
    "adventures.show",
    "adventures.grant",
    "adventures.complete",
    "goldenthread.show",
    "goldenthread.set",
    "goldenthread.reset",
    "boards.show",
    "boards.clear",
    "daily.set",
    "tome.set",
    "rested.set",
    "challenge.show",
    "challenge.start",
    "challenge.stop",
    "pvp.open",
    "pvp.show",
    "collection.grant",
    "collection.remove",
    "collection.list",
    "item.search",
    "audit.tail",
    "mob.list",
    "mob.spawn",
    "mob.titan",
    "mob.despawn",
    "mob.kill",
    "tower.run",
    "player.where",
    "cornerstone.import",
    "garden.list",
    "garden.age",
    "crafting.skill",
    "trade.list",
    "market.list",
    "market.cancel",
    "server.reload",
    "account.snapshots",
    "account.restore",
    "account.export",
    "account.delete",
    "economy.flow",
    "trade.history",
    "claims.grant_all",
    "club.list",
    "club.show",
    "club.disband",
    "club.detached",
    "club.restore",
    "club.purge",
    "auth.ticket",
    "auth.revoke",
    "auth.status",
    "auth.signup",
    "auth.sessions",
    "invite.create",
    "invite.list",
    "invite.revoke",
    "redeem.create",
    "account.setup_code",
    "account.ban",
    "account.unban",
    "account.mute",
    "account.unmute",
    "account.sanctions",
    "session.kick",
    "reports.list",
    "reports.resolve",
    "server.say",
    "server.motd",
    "server.lock",
    "server.shutdown",
    "server.state",
    "server.backup",
    "account.rename",
    "account.reclaim_names",
    "admin.role",
    "account.record",
    "account.note",
    "account.trade_block",
    "account.trade_unblock",
    "access.deny",
    "access.undeny",
    "access.denied",
    "player.command",
];

/// Methods without parameters: `params` may be absent, `null` or `{}`.
const PARAMLESS: [&str; 20] = [
    "status",
    "auth.status",
    "invite.list",
    "club.list",
    "club.detached",
    "server.metrics",
    "server.net",
    "mob.list",
    "server.reload",
    "account.list",
    "account.pending",
    "world.list",
    "puppet.list",
    "challenge.show",
    "challenge.stop",
    "pvp.show",
    "trade.list",
    "server.state",
    "server.backup",
    "admin.role",
];

/// One admin request.
///
/// Serialized adjacently tagged, e.g. `{"method": "account.deny", "params": {"account": 3}}`;
/// methods without parameters omit `params`. Each variant names the result type the backend
/// returns (see [`crate::results`]). Not `Eq`: `puppet.act` carries coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Request {
    /// `status`: version, uptime, roles and connected players; returns
    /// [`ServerStatus`](crate::results::ServerStatus).
    #[serde(rename = "status")]
    Status,
    /// `server.metrics`: what trvd measured of its own work, read without queueing any work;
    /// returns [`Metrics`](crate::results::Metrics).
    #[serde(rename = "server.metrics")]
    ServerMetrics,
    /// `server.net`: the bytes trvd's connections moved, per player and in all, their round
    /// trips and the budget, read only; returns [`NetReport`](crate::results::NetReport).
    #[serde(rename = "server.net")]
    ServerNet,
    /// `telemetry.report`: trvd's telemetry over a window (client calls it left unanswered,
    /// potential issues, use counts), read only; returns
    /// [`TelemetryReport`](crate::results::TelemetryReport).
    #[serde(rename = "telemetry.report")]
    TelemetryReport(TelemetryReportParams),
    /// `telemetry.export`: the whole telemetry of a window as one JSON document to hand on,
    /// times to the hour and runs numbered, read only; returns
    /// [`TelemetryExport`](crate::results::TelemetryExport).
    #[serde(rename = "telemetry.export")]
    TelemetryExport(TelemetryExportParams),
    /// `account.list`: every known account; returns a list of
    /// [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.list")]
    AccountList,
    /// `account.allow`: allow a Glyph account to log in, creating its local account (import state
    /// `never`) when it is new; returns [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.allow")]
    AccountAllow(AccountAllowParams),
    /// `account.deny`: take an account off the allow-list, keeping its local data; returns
    /// [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.deny")]
    AccountDeny(AccountParams),
    /// `account.pending`: logins refused because the account is unknown (kept in trvd's memory
    /// only); returns a list of [`PendingLogin`](crate::results::PendingLogin).
    #[serde(rename = "account.pending")]
    AccountPending,
    /// `account.allow_pending`: allow the account behind a pending login; returns
    /// [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.allow_pending")]
    AccountAllowPending(AllowPendingParams),
    /// `account.reset_profile`: wipe an account's profile (characters, inventory, collections
    /// with its owned classes, profile metadata, held items) after snapshotting it, so that its
    /// next login starts from the generic profile and the starter class (requires `confirm:
    /// true`; refused while the account is online). Cornerstones are kept. Returns
    /// [`ProfileResetReport`](crate::results::ProfileResetReport).
    #[serde(rename = "account.reset_profile")]
    AccountResetProfile(AccountResetProfileParams),
    /// `import.status`: an account's import state; returns
    /// [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.status")]
    ImportStatus(AccountParams),
    /// `import.arm`: relay the account's next login to the official servers and decode its
    /// profile into staging only; returns [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.arm")]
    ImportArm(AccountParams),
    /// `import.cancel`: disarm an armed re-import or discard staged rows; returns
    /// [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.cancel")]
    ImportCancel(AccountParams),
    /// `import.apply`: merge staged rows into the account's local data (with `dry_run`, only
    /// report what would change); returns [`ApplyReport`](crate::results::ApplyReport).
    #[serde(rename = "import.apply")]
    ImportApply(ImportApplyParams),
    /// `import.skip`: mark an account that was never imported as imported, with an empty
    /// profile, so that its next login is local without the first-entrance import (requires
    /// `confirm: true`). For test accounts; a real import can follow with `import.arm` and
    /// `import.apply`. Returns
    /// [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.skip")]
    ImportSkip(ImportSkipParams),
    /// `world.list`: every world; returns a list of
    /// [`WorldSummary`](crate::results::WorldSummary).
    #[serde(rename = "world.list")]
    WorldList,
    /// `world.create`: add a world; returns [`WorldSummary`](crate::results::WorldSummary).
    #[serde(rename = "world.create")]
    WorldCreate(WorldCreateParams),
    /// `world.reset`: discard every block edit of a world (requires `confirm: true`); returns
    /// [`WorldResetReport`](crate::results::WorldResetReport).
    #[serde(rename = "world.reset")]
    WorldReset(WorldResetParams),
    /// `world.protect`: add a protected, non-editable box to a world; returns
    /// [`ProtectedArea`](crate::results::ProtectedArea).
    #[serde(rename = "world.protect")]
    WorldProtect(WorldProtectParams),
    /// `world.unprotect`: remove a protected area; returns the removed
    /// [`ProtectedArea`](crate::results::ProtectedArea).
    #[serde(rename = "world.unprotect")]
    WorldUnprotect(WorldUnprotectParams),
    /// `world.pvp`: turn PvP on or off in a world, so that every player there can damage every
    /// other; returns [`WorldPvpReport`](crate::results::WorldPvpReport).
    #[serde(rename = "world.pvp")]
    WorldPvp(WorldPvpParams),
    /// `world.protection`: turn a world's official protection on or off; off, trvd sends the
    /// world's map data opened, so that every block can be mined, and every player there gets its
    /// columns again; returns [`WorldProtectionReport`](crate::results::WorldProtectionReport).
    #[serde(rename = "world.protection")]
    WorldProtection(WorldProtectionParams),
    /// `world.areas`: a world's protected areas; returns a list of
    /// [`ProtectedArea`](crate::results::ProtectedArea).
    #[serde(rename = "world.areas")]
    WorldAreas(WorldParams),
    /// `world.assign`: send an account's next logins straight to a world, or back to the hub
    /// with no world, until trvd restarts; for tests. Returns
    /// [`WorldAssignment`](crate::results::WorldAssignment).
    #[serde(rename = "world.assign")]
    WorldAssign(WorldAssignParams),
    /// `world.tp`: move a player in a world to another world, as a world change, or within its
    /// world to a point; returns [`WorldTravel`](crate::results::WorldTravel).
    #[serde(rename = "world.tp")]
    WorldTp(WorldTpParams),
    /// `world.zone`: the zone, biome and level of an adventure world's column, its ground's
    /// height and the dungeon standing there; returns [`ZoneReport`](crate::results::ZoneReport).
    #[serde(rename = "world.zone")]
    WorldZone(WorldZoneParams),
    /// `world.dungeons`: the dungeons placed in an adventure world; returns
    /// [`DungeonList`](crate::results::DungeonList).
    #[serde(rename = "world.dungeons")]
    WorldDungeons(WorldParams),
    /// `world.dungeon_place`: place a dungeon kit in an adventure world at a column, or near its
    /// spawn; the ground is cut around it and the players there get its columns again. Returns
    /// [`DungeonPlaced`](crate::results::DungeonPlaced).
    #[serde(rename = "world.dungeon_place")]
    WorldDungeonPlace(WorldDungeonPlaceParams),
    /// `world.place_object`: place an object in a loaded world at a block cell, as the server's:
    /// a placeable item's object or the object itself, through the guard a stamp passes, audited
    /// (`world.place_objects`). For what the game's own placement rules refuse a player (a
    /// community chest is not placed on public worlds, FACT the item's 0x64 field 4). Returns
    /// [`ObjectPlaced`](crate::results::ObjectPlaced).
    #[serde(rename = "world.place_object")]
    WorldPlaceObject(WorldPlaceObjectParams),
    /// `world.regen`: make an adventure world's ground anew from its recipe, with another seed
    /// (requires `confirm: true`): its block edits and placed dungeons go, and the players there
    /// load it again. Returns [`WorldRegenReport`](crate::results::WorldRegenReport).
    #[serde(rename = "world.regen")]
    WorldRegen(WorldRegenParams),
    /// `puppet.add`: put a puppet, a player trvd runs itself for tests, into a world (the hub
    /// by default), playing an allowed local account that is not in a world; returns
    /// [`PuppetStatus`](crate::results::PuppetStatus). Puppets live in trvd's memory only.
    #[serde(rename = "puppet.add")]
    PuppetAdd(PuppetAddParams),
    /// `puppet.list`: every puppet, by id; returns a list of
    /// [`PuppetStatus`](crate::results::PuppetStatus).
    #[serde(rename = "puppet.list")]
    PuppetList,
    /// `puppet.status`: a puppet's state and what it received; returns
    /// [`PuppetStatus`](crate::results::PuppetStatus).
    #[serde(rename = "puppet.status")]
    PuppetStatus(PuppetParams),
    /// `puppet.act`: have a puppet do something ([`PuppetAction`]); returns its
    /// [`PuppetStatus`](crate::results::PuppetStatus).
    #[serde(rename = "puppet.act")]
    PuppetAct(PuppetActParams),
    /// `puppet.remove`: take a puppet out of its world; returns its
    /// [`PuppetStatus`](crate::results::PuppetStatus) as it was last.
    #[serde(rename = "puppet.remove")]
    PuppetRemove(PuppetParams),
    /// `inventory.grant`: give an account's player `count` of the item `prefab`, into the
    /// container its category names, onto a stack of it first, all of it or nothing; a player in
    /// a world sees it at once, an account in no world finds it at its next login. Returns the
    /// slots that changed as an [`InventoryReport`](crate::results::InventoryReport).
    #[serde(rename = "inventory.grant")]
    InventoryGrant(InventoryGrantParams),
    /// `inventory.remove`: take `count` of the item in a slot of an account's player away for
    /// good, its whole stack without `count`; returns the slot as an
    /// [`InventoryReport`](crate::results::InventoryReport).
    #[serde(rename = "inventory.remove")]
    InventoryRemove(InventoryRemoveParams),
    /// `inventory.list`: every item an account's player holds; returns an
    /// [`InventoryReport`](crate::results::InventoryReport).
    #[serde(rename = "inventory.list")]
    InventoryList(AccountParams),
    /// `gear.grant`: give an account's player one piece of the equipment `prefab`, or of a
    /// random loot piece (of `item_type` when given), as `inventory.grant` gives; its rarity,
    /// level, stats and style as given, the rest rolled by the game's rules, which trvd checks
    /// what is given against. Returns an [`InventoryReport`](crate::results::InventoryReport)
    /// with the piece made.
    #[serde(rename = "gear.grant")]
    GearGrant(GearGrantParams),
    /// `gear.restat`: every stored piece from Radiant up whose rolls lie below
    /// data/gear_values.yaml's rows, raised to them; a dry run unless `apply`, which is refused
    /// while a player is in a world; returns a [`GearRestatReport`](crate::results::GearRestatReport).
    #[serde(rename = "gear.restat")]
    GearRestat(GearRestatParams),
    /// `gem.grant`: give an account's player one gem, the `prefab` or the one of `element`,
    /// `size`, `ability` and `tier`, as `inventory.grant` gives; its level and stats as given,
    /// the rest rolled by the game's rules, which trvd checks what is given against. Returns an
    /// [`InventoryReport`](crate::results::InventoryReport) with the gem made.
    #[serde(rename = "gem.grant")]
    GemGrant(GemGrantParams),
    /// `xp.grant`: give a class of an account's player `amount` experience, its active class
    /// without `class`, levels gained as a kill's are: a player in a world sees it at once as it
    /// sees a kill's experience and level up, an account in no world has it stored. Returns a
    /// [`ClassProgressReport`](crate::results::ClassProgressReport).
    #[serde(rename = "xp.grant")]
    XpGrant(XpGrantParams),
    /// `level.set`: set a class of an account's player to `level` with no experience into it, its
    /// active class without `class`, up or down; told and stored as `xp.grant`. Returns a
    /// [`ClassProgressReport`](crate::results::ClassProgressReport).
    #[serde(rename = "level.set")]
    LevelSet(LevelSetParams),
    /// `subclass.set`: give a class of an account's player another class it owns as its subclass,
    /// or none; checked only for both owned and the subclass not the class itself, nothing paid;
    /// stored, audited, and seen at once by a player in a world. Returns a
    /// [`SubclassReport`](crate::results::SubclassReport).
    #[serde(rename = "subclass.set")]
    SubclassSet(SubclassSetParams),
    /// `progression.show`: an account's progression statuses (the star chart's among them), each
    /// system's upgrades held, nodes unlocked and claims paid; a
    /// [`ProgressionReport`](crate::results::ProgressionReport).
    #[serde(rename = "progression.show")]
    ProgressionShow(AccountParams),
    /// `progression.set`: one node of a system trvd serves unlocked, upgraded or cleared (with
    /// the upgrades held under it), the status made with its roots first; nothing taken, given
    /// back or paid; stored, audited, and seen at once by a player in a world. Returns a
    /// [`ProgressionReport`](crate::results::ProgressionReport).
    #[serde(rename = "progression.set")]
    ProgressionSet(ProgressionSetParams),
    /// `mastery.grant`: give an account's player `amount` TRV mastery experience, levels gained
    /// in turn by the game's mastery track, its power rank with them; told and stored as
    /// `xp.grant`. Returns a [`MasteryReport`](crate::results::MasteryReport).
    #[serde(rename = "mastery.grant")]
    MasteryGrant(MasteryGrantParams),
    /// `mastery.set`: set an account's player's TRV mastery to `level` with no experience into
    /// it, up or down (0: no mastery); told and stored as `xp.grant`. Returns a
    /// [`MasteryReport`](crate::results::MasteryReport).
    #[serde(rename = "mastery.set")]
    MasterySet(MasterySetParams),
    /// `account.privilege`: an account's player as staff (privilege 400, which the client needs
    /// to open a community chest) or a player again (100); stored, audited, and told at once to a
    /// player in a world. Returns a [`PrivilegeReport`](crate::results::PrivilegeReport).
    #[serde(rename = "account.privilege")]
    AccountPrivilege(AccountPrivilegeParams),
    /// `account.collections`: an account's all-collections test switch, `all` owning every
    /// collectable but the recipes and the badges play earns, `earned` what it owns of its own
    /// (the default); stored, audited, and seen at once by a player in a world, its rows kept
    /// either way. Returns a [`CollectionsModeReport`](crate::results::CollectionsModeReport).
    #[serde(rename = "account.collections")]
    AccountCollections(AccountCollectionsParams),
    /// `wallet.grant`: give an account `amount` credits or cubits, or take them back with an
    /// amount below 0, never past 0; kept in its wallet's ledger, audited, and shown at once to a
    /// player in a world. Returns a [`WalletReport`](crate::results::WalletReport), which names no
    /// balance.
    #[serde(rename = "wallet.grant")]
    WalletGrant(WalletGrantParams),
    /// `store.grant`: give an account a store product, one no tab lists included, or a named list,
    /// as a purchase gives it (the classes it lacks without switching, the items, the credits), all
    /// or nothing, audited, and shown at once to a player in a world. Returns a
    /// [`StoreGrantReport`](crate::results::StoreGrantReport).
    #[serde(rename = "store.grant")]
    StoreGrant(StoreGrantParams),
    /// `claims.list`: an account's claims, each its template's key, state, whether seen and
    /// listed, and its times, nothing of what it holds; returns
    /// [`ClaimsReport`](crate::results::ClaimsReport).
    #[serde(rename = "claims.list")]
    ClaimsList(AccountParams),
    /// `claims.grant`: a claim that waits in an account's Claims window, of a template's key or
    /// of an item, told at once to a player in a world; returns
    /// [`ClaimGranted`](crate::results::ClaimGranted).
    #[serde(rename = "claims.grant")]
    ClaimsGrant(ClaimsGrantParams),
    /// `metrics.show`: an account's counters that are not 0, by name;
    /// [`MetricsReport`](crate::results::MetricsReport).
    #[serde(rename = "metrics.show")]
    MetricsShow(AccountParams),
    /// `metrics.set`: one of an account's counters set, shown at once to a player in a world;
    /// [`MetricsReport`](crate::results::MetricsReport).
    #[serde(rename = "metrics.set")]
    MetricsSet(MetricsSetParams),
    /// `badges.list`: an account's badge groups, the tiers paid and the next goal;
    /// [`BadgesReport`](crate::results::BadgesReport).
    #[serde(rename = "badges.list")]
    BadgesList(AccountParams),
    /// `badges.grant`: one badge tier paid and marked as play would pay it, refused when it is not
    /// its group's next; [`BadgesReport`](crate::results::BadgesReport).
    #[serde(rename = "badges.grant")]
    BadgesGrant(BadgesGrantParams),
    /// `titles.list`: the titles an account owns, where each is worn, and its name colours;
    /// [`TitlesReport`](crate::results::TitlesReport).
    #[serde(rename = "titles.list")]
    TitlesList(AccountParams),
    /// `titles.grant`: a title of the world's `TitleService` (or `all`) given or taken, a name
    /// colour given for some days or taken, shown at once to a player in a world;
    /// [`TitlesReport`](crate::results::TitlesReport).
    #[serde(rename = "titles.grant")]
    TitlesGrant(TitlesGrantParams),
    /// `adventures.show`: an account's adventures, held and done, and today's counts;
    /// [`AdventuresReport`](crate::results::AdventuresReport).
    #[serde(rename = "adventures.show")]
    AdventuresShow(AccountParams),
    /// `adventures.grant`: an adventure given to a player in a world as its giver would, past the
    /// giver's offer but under the client's limits; [`AdventuresReport`](crate::results::AdventuresReport).
    #[serde(rename = "adventures.grant")]
    AdventuresGrant(AdventureParams),
    /// `adventures.complete`: a held adventure of a player in a world completed and paid as play
    /// would; [`AdventuresReport`](crate::results::AdventuresReport).
    #[serde(rename = "adventures.complete")]
    AdventuresComplete(AdventureParams),
    /// `goldenthread.show`: an account's golden thread, the step it holds and those done;
    /// [`GoldenThreadReport`](crate::results::GoldenThreadReport).
    #[serde(rename = "goldenthread.show")]
    GoldenThreadShow(AccountParams),
    /// `goldenthread.set`: an account's golden thread done up to a step and the next held, or done
    /// whole at its last; [`GoldenThreadReport`](crate::results::GoldenThreadReport).
    #[serde(rename = "goldenthread.set")]
    GoldenThreadSet(GoldenThreadParams),
    /// `goldenthread.reset`: an account's golden thread given back from its start step, as a new
    /// account begins it; [`GoldenThreadReport`](crate::results::GoldenThreadReport).
    #[serde(rename = "goldenthread.reset")]
    GoldenThreadReset(AccountParams),
    /// `boards.show`: a leaderboard's rows in its current period, or the one before;
    /// [`BoardReport`](crate::results::BoardReport).
    #[serde(rename = "boards.show")]
    BoardsShow(BoardsShowParams),
    /// `boards.clear`: a leaderboard's scores of its current period removed, every account's or
    /// one's; [`BoardReport`](crate::results::BoardReport) of what is left.
    #[serde(rename = "boards.clear")]
    BoardsClear(BoardsClearParams),
    /// `daily.set`: an account's Star Bar on today, its stars or fills set or its day started
    /// anew, shown at once to a player in a world; with nothing to set, only shown; returns
    /// [`DailyReport`](crate::results::DailyReport).
    #[serde(rename = "daily.set")]
    DailySet(DailySetParams),
    /// `tome.set`: an account's tome bars in this week, their charges set or the tomes asleep
    /// woken, shown at once to a player in a world; with nothing to set, only shown; returns
    /// [`TomeReport`](crate::results::TomeReport).
    #[serde(rename = "tome.set")]
    TomeSet(TomeSetParams),
    /// `rested.set`: an account's rested pool, its minutes set, shown at once to a player in a
    /// world; with nothing to set, only shown; returns
    /// [`RestedReport`](crate::results::RestedReport).
    #[serde(rename = "rested.set")]
    RestedSet(RestedSetParams),
    /// `challenge.show`: the hourly challenge's runs now, the next scheduled start and the
    /// rotation; returns [`ChallengeReport`](crate::results::ChallengeReport).
    #[serde(rename = "challenge.show")]
    ChallengeShow,
    /// `challenge.start`: a challenge of the rotation run now in every hub and adventure world,
    /// those made later too, for its minutes; refused for a key not in the rotation and for
    /// minutes outside 1 to [`CHALLENGE_MINUTES_MAX`]. Returns
    /// [`ChallengeReport`](crate::results::ChallengeReport).
    #[serde(rename = "challenge.start")]
    ChallengeStart(ChallengeStartParams),
    /// `challenge.stop`: the run on now ended in every world, a scheduled one kept off until its
    /// own end; returns [`ChallengeReport`](crate::results::ChallengeReport).
    #[serde(rename = "challenge.stop")]
    ChallengeStop,
    /// `pvp.open`: a PvP match of a mode (data/minigames.yaml's `pvp.modes`) in a world of its own
    /// on a PvP map of the dungeon archive, its lobby taking players through the hub's portal of
    /// the mode until it starts; refused without the archive, for a mode or map it lacks, and for
    /// kills or minutes outside 1 to [`PVP_KILLS_MAX`] and [`PVP_MINUTES_MAX`]. Returns
    /// [`PvpReport`](crate::results::PvpReport).
    #[serde(rename = "pvp.open")]
    PvpOpen(PvpOpenParams),
    /// `pvp.show`: the PvP matches now; returns a list of
    /// [`PvpReport`](crate::results::PvpReport).
    #[serde(rename = "pvp.show")]
    PvpShow,
    /// `collection.grant`: give an account collectables, stored as its own: one by its key, or
    /// every one of a kind; a player in a world sees its collections, bar and power rank change
    /// at once, an account in no world finds it at its next login. Of kind recipe it unlocks
    /// recipes, and `collection.remove` locks them again, a recipe every player knows refused,
    /// as is removing a collectable the game gives every player. Returns a
    /// [`CollectionReport`](crate::results::CollectionReport).
    #[serde(rename = "collection.grant")]
    CollectionGrant(CollectionParams),
    /// `collection.remove`: take collectables away from an account, as `collection.grant`
    /// names them; one that stands on its bar leaves its bar slot empty. Returns a
    /// [`CollectionReport`](crate::results::CollectionReport).
    #[serde(rename = "collection.remove")]
    CollectionRemove(CollectionParams),
    /// `collection.list`: an account's all-collections switch and, of each kind or of one, how
    /// many it owns and those it owns of its own, the game's defaults marked. Returns a
    /// [`CollectionListReport`](crate::results::CollectionListReport).
    #[serde(rename = "collection.list")]
    CollectionList(CollectionListParams),
    /// `item.search`: the items whose display name or prefab holds every word of `query`, case
    /// aside, exact matches first, at most `limit`; returns
    /// [`ItemMatches`](crate::results::ItemMatches). For the grants that take a partial name
    /// (`trvctl item grant`, `gear grant`, `gem grant`, `puppet act equip`).
    #[serde(rename = "item.search")]
    ItemSearch(ItemSearchParams),
    /// `audit.tail`: the last `n` audit rows, oldest first; returns a list of
    /// [`AuditEntry`](crate::results::AuditEntry).
    #[serde(rename = "audit.tail")]
    AuditTail(AuditTailParams),
    /// `mob.list`: the mobs `mob.spawn` and `!spawn` know, by name; returns
    /// [`MobList`](crate::results::MobList).
    #[serde(rename = "mob.list")]
    MobList,
    /// `mob.spawn`: bring `count` mobs of `mob` into being beside an account's player in its
    /// world, as its `!spawn <mob> <count>` would; returns
    /// [`MobSpawnReport`](crate::results::MobSpawnReport).
    #[serde(rename = "mob.spawn")]
    MobSpawn(MobSpawnParams),
    /// `mob.titan`: bring the Titan of a Shadow Tower floor into being beside an account's player
    /// in its world, as its `!titan <floor> <difficulty>` would; returns
    /// [`MobSpawnReport`](crate::results::MobSpawnReport).
    #[serde(rename = "mob.titan")]
    MobTitan(MobTitanParams),
    /// `mob.despawn`: take every spawned mob of an account's player's world away, as its
    /// `!despawn` would; returns [`MobDespawnReport`](crate::results::MobDespawnReport).
    #[serde(rename = "mob.despawn")]
    MobDespawn(AccountParams),
    /// `mob.kill`: kill the live mobs near an account's player, or a dungeon's bosses alone, each
    /// as a hit of the player's would, its kill the player's; returns
    /// [`MobKillReport`](crate::results::MobKillReport).
    #[serde(rename = "mob.kill")]
    MobKill(MobKillParams),
    /// `tower.run`: take an account's player into a Shadow Tower run of one room of a kit, then
    /// its floor's Pinnacle, drawn by a seed, as the dungeon sweep's; returns
    /// [`TowerRunReport`](crate::results::TowerRunReport), each room's plan and checks.
    #[serde(rename = "tower.run")]
    TowerRun(TowerRunParams),
    /// `player.where`: the world and the point an account's player stands at, as its `!where`
    /// tells it; returns [`PlayerWhereabouts`](crate::results::PlayerWhereabouts).
    #[serde(rename = "player.where")]
    PlayerWhere(AccountParams),
    /// `cornerstone.import`: trvd reads the text of a `trv-cornerstone/1` file (`trvcap
    /// cornerstone`) and saves it as a new revision of an account's cornerstone slot, which the
    /// slot's next claim raises; refused while that slot's cornerstone stands in a world. Returns
    /// a [`CornerstoneImported`](crate::results::CornerstoneImported).
    #[serde(rename = "cornerstone.import")]
    CornerstoneImport(CornerstoneImportParams),
    /// `garden.list`: how many plants of each kind and state an account's garden holds, its
    /// standing cornerstone's or else its selected slot's; returns
    /// [`GardenReport`](crate::results::GardenReport).
    #[serde(rename = "garden.list")]
    GardenList(AccountParams),
    /// `garden.age`: every time of an account's standing garden moved back, so that it grows at
    /// once; returns [`GardenAged`](crate::results::GardenAged).
    #[serde(rename = "garden.age")]
    GardenAge(GardenAgeParams),
    /// `crafting.skill`: an account's skill in one profession set; returns
    /// [`SkillSet`](crate::results::SkillSet).
    #[serde(rename = "crafting.skill")]
    CraftingSkill(CraftingSkillParams),
    /// `trade.list`: each trading post in use in a served world, with its listed players and its
    /// trades; returns a list of [`TradePostReport`](crate::results::TradePostReport).
    #[serde(rename = "trade.list")]
    TradeList,
    /// `market.list`: the Marketplace's listings, of one seller or in one state or all, by
    /// seller, then slot; returns a list of [`ListingReport`](crate::results::ListingReport).
    #[serde(rename = "market.list")]
    MarketList(MarketListParams),
    /// `market.cancel`: an open listing revoked, so that its seller claims its stack back with
    /// the fee; refused for a sold or revoked one. Returns a
    /// [`ListingCancelled`](crate::results::ListingCancelled).
    #[serde(rename = "market.cancel")]
    MarketCancel(MarketCancelParams),
    /// `server.reload`: trvd.yaml read again, its keys that may change live applied, the data
    /// files of `world.data_dir` read again for the worlds made from now on, and a patched client
    /// build let in; returns [`ReloadReport`](crate::operations::ReloadReport).
    #[serde(rename = "server.reload")]
    ServerReload,
    /// `account.snapshots`: the copies of an account's profile the store took before an import,
    /// a reset or a restore; returns a list of [`SnapshotInfo`](crate::operations::SnapshotInfo).
    #[serde(rename = "account.snapshots")]
    AccountSnapshots(AccountParams),
    /// `account.restore`: an account's profile put back as a snapshot holds it (requires
    /// `confirm: true`; refused while the account is online); returns
    /// [`RestoreResult`](crate::operations::RestoreResult).
    #[serde(rename = "account.restore")]
    AccountRestore(crate::operations::RestoreParams),
    /// `account.export`: everything the store holds of an account, as JSON, but its login secrets.
    #[serde(rename = "account.export")]
    AccountExport(AccountParams),
    /// `account.delete`: an account erased on request (requires `confirm: true`; refused while it
    /// is online): its rows deleted, the ledgers and the clubs' records kept under its id, its
    /// name gone and its logins refused; returns [`DeleteResult`](crate::operations::DeleteResult).
    #[serde(rename = "account.delete")]
    AccountDelete(crate::operations::DeleteParams),
    /// `economy.flow`: an account's newest item and currency moves; returns
    /// [`EconomyFlow`](crate::operations::EconomyFlow).
    #[serde(rename = "economy.flow")]
    EconomyFlow(crate::operations::FlowParams),
    /// `trade.history`: the newest finished trades, of one account or all; returns a list of
    /// [`TradeHistoryRow`](crate::operations::TradeHistoryRow).
    #[serde(rename = "trade.history")]
    TradeHistory(crate::operations::TradeHistoryParams),
    /// `claims.grant_all`: an ad-hoc claim of several stacks given to every allowed account, which
    /// expires after some days; returns [`GrantedAll`](crate::operations::GrantedAll).
    #[serde(rename = "claims.grant_all")]
    ClaimsGrantAll(crate::operations::GrantAllParams),
    /// `club.list`: every live club; returns a list of
    /// [`ClubSummary`](crate::results::ClubSummary).
    #[serde(rename = "club.list")]
    ClubList,
    /// `club.show`: a club's members by account and rank and its ranks' permissions; returns a
    /// [`ClubReport`](crate::results::ClubReport).
    #[serde(rename = "club.show")]
    ClubShow(ClubParams),
    /// `club.disband`: a club disbanded as its Master would, its members told, its rows and world
    /// kept in the store; returns the [`ClubSummary`](crate::results::ClubSummary) it had.
    #[serde(rename = "club.disband")]
    ClubDisband(ClubParams),
    /// `club.detached`: every disbanded club the store keeps, with its world and what its
    /// storage holds; returns a list of [`DetachedClub`](crate::results::DetachedClub).
    #[serde(rename = "club.detached")]
    ClubDetached,
    /// `club.restore`: a disbanded club live again under a Master, its world, chests and name as
    /// they were; refused while a live club holds the name; returns the
    /// [`ClubSummary`](crate::results::ClubSummary) it has now.
    #[serde(rename = "club.restore")]
    ClubRestore(ClubRestoreParams),
    /// `club.purge`: a disbanded club and its world deleted for good, refused while its chests or
    /// a chest in its world hold an item or its world is loaded; returns
    /// [`PurgedClub`](crate::results::PurgedClub).
    #[serde(rename = "club.purge")]
    ClubPurge(ClubIdParams),
    /// `auth.ticket`: a ticket trvd signs for an account, as its login endpoint issues one but
    /// bound to no address, for tests and a rig's `-T` file; libre mode only; returns
    /// [`IssuedTicket`](crate::results::IssuedTicket).
    #[serde(rename = "auth.ticket")]
    AuthTicket(AccountParams),
    /// `auth.revoke`: every live ticket of an account revoked and its session ended, so it logs
    /// in again with its password; returns [`RevokedTickets`](crate::results::RevokedTickets).
    #[serde(rename = "auth.revoke")]
    AuthRevoke(AccountParams),
    /// `auth.status`: the auth mode, the sign-up rules in force and where they come from, the key
    /// exchange and counts of logins, waiting sign-ups and live tickets; returns
    /// [`AuthStatus`](crate::results::AuthStatus).
    #[serde(rename = "auth.status")]
    AuthStatus,
    /// `auth.signup`: switch sign-up to open or by invite and approval on or off, kept over
    /// trvd.yaml's `auth.signup` and `auth.approval`; returns
    /// [`AuthStatus`](crate::results::AuthStatus).
    #[serde(rename = "auth.signup")]
    AuthSignup(AuthSignupParams),
    /// `auth.sessions`: the live tickets, of one account or all, newest first; returns a list of
    /// [`TicketInfo`](crate::results::TicketInfo).
    #[serde(rename = "auth.sessions")]
    AuthSessions(AuthSessionsParams),
    /// `invite.create`: an invite code for `uses` sign-ups, ending after `days` (none: never);
    /// the code is shown this once; returns [`CodeIssued`](crate::results::CodeIssued).
    #[serde(rename = "invite.create")]
    InviteCreate(InviteCreateParams),
    /// `invite.list`: every invite and setup code, newest first, without the codes; returns a
    /// list of [`CodeInfo`](crate::results::CodeInfo).
    #[serde(rename = "invite.list")]
    InviteList,
    /// `invite.revoke`: an invite or setup code stops working; returns
    /// [`CodeInfo`](crate::results::CodeInfo).
    #[serde(rename = "invite.revoke")]
    InviteRevoke(InviteRevokeParams),
    /// `redeem.create`: a redeem code each of `uses` accounts may redeem once with `/redeem`,
    /// for a claim of a template or of items, ending after `days` (none: never); `invite.list` and
    /// `invite.revoke` take it too; returns [`CodeIssued`](crate::results::CodeIssued).
    #[serde(rename = "redeem.create")]
    RedeemCreate(crate::operations::RedeemCreateParams),
    /// `account.setup_code`: a one-use code that sets an existing account's login name and
    /// password on the sign-up page (a Glyph-era account's first, or a forgotten password's new
    /// one), ending after `days`; returns [`CodeIssued`](crate::results::CodeIssued).
    #[serde(rename = "account.setup_code")]
    AccountSetupCode(SetupCodeParams),
    /// `account.ban`: the account may not log in until the ban ends (`minutes`; for good
    /// without), a player online leaving at once; kept with its reason in the account's
    /// history; returns [`Sanctioned`](crate::results::Sanctioned).
    #[serde(rename = "account.ban")]
    AccountBan(BanParams),
    /// `account.unban`: every ban of the account in force lifted; returns
    /// [`Lifted`](crate::results::Lifted).
    #[serde(rename = "account.unban")]
    AccountUnban(AccountParams),
    /// `account.mute`: the account may read chat but not speak, in every kind of chat or one,
    /// until the mute ends (`minutes`; for good without); returns
    /// [`Sanctioned`](crate::results::Sanctioned).
    #[serde(rename = "account.mute")]
    AccountMute(MuteParams),
    /// `account.unmute`: every mute of the account in force lifted; returns
    /// [`Lifted`](crate::results::Lifted).
    #[serde(rename = "account.unmute")]
    AccountUnmute(AccountParams),
    /// `account.sanctions`: an account's bans, mutes and kicks, newest first, and the spam
    /// reports against it; returns [`AccountSanctions`](crate::results::AccountSanctions).
    #[serde(rename = "account.sanctions")]
    AccountSanctions(AccountParams),
    /// `session.kick`: a player online told a line, then logged off or sent to the hub; it may
    /// come back at once; returns [`Kicked`](crate::results::Kicked).
    #[serde(rename = "session.kick")]
    SessionKick(KickParams),
    /// `reports.list`: the spam reports players filed, open ones or all, newest first; returns a
    /// list of [`ReportInfo`](crate::results::ReportInfo).
    #[serde(rename = "reports.list")]
    ReportsList(ReportsListParams),
    /// `reports.resolve`: an open spam report closed with an outcome; returns
    /// [`ReportInfo`](crate::results::ReportInfo).
    #[serde(rename = "reports.resolve")]
    ReportsResolve(ReportResolveParams),
    /// `server.say`: a line in every player's chat, or in one world's; returns
    /// [`Announced`](crate::results::Announced).
    #[serde(rename = "server.say")]
    ServerSay(ServerSayParams),
    /// `server.motd`: the line every player reads at login, set or (without `text`) cleared;
    /// returns [`ServerState`](crate::results::ServerState).
    #[serde(rename = "server.motd")]
    ServerMotd(MotdParams),
    /// `server.lock`: logins kept to staff and chat admins (on) or open again (off), kept over a
    /// restart; returns [`ServerState`](crate::results::ServerState).
    #[serde(rename = "server.lock")]
    ServerLock(LockParams),
    /// `server.shutdown`: the official countdown in chat, logins locked at its last minute,
    /// then trvd stops (and, with `restart`, exits for its service to start it again); or a
    /// countdown called off; returns [`ServerState`](crate::results::ServerState).
    #[serde(rename = "server.shutdown")]
    ServerShutdown(ShutdownParams),
    /// `server.state`: the lock, the message of the day, a countdown and the open spam reports;
    /// returns [`ServerState`](crate::results::ServerState).
    #[serde(rename = "server.state")]
    ServerState,
    /// `server.backup`: a copy of the database written and checked while trvd runs, the oldest
    /// copies past `store.backup_keep` removed; returns
    /// [`BackupReport`](crate::results::BackupReport).
    #[serde(rename = "server.backup")]
    ServerBackup,
    /// `account.rename`: the account's in-game name set to `name` by the game's name rules, or
    /// with `next_login` freed for its player to choose at its next login; a player online logs
    /// off to come back under it; returns [`Renamed`](crate::results::Renamed).
    #[serde(rename = "account.rename")]
    AccountRename(RenameParams),
    /// `account.reclaim_names`: the names of accounts not logged in for `days` listed, and with
    /// `apply` freed for their players to choose again; returns
    /// [`Reclaimed`](crate::results::Reclaimed).
    #[serde(rename = "account.reclaim_names")]
    AccountReclaimNames(ReclaimParams),
    /// `admin.role`: what this connection may do, answered by the endpoint itself; returns
    /// [`RoleInfo`](crate::results::RoleInfo).
    #[serde(rename = "admin.role")]
    AdminRole,
    /// `account.record`: what moderation knows of an account: its last login, the world its
    /// player is in, its sanctions, the spam reports against it, the notes on it and the accounts
    /// that logged in from one of its addresses; returns
    /// [`AccountRecord`](crate::results::AccountRecord).
    #[serde(rename = "account.record")]
    AccountRecord(AccountParams),
    /// `account.note`: a note on an account, kept in its record; returns
    /// [`NoteInfo`](crate::results::NoteInfo).
    #[serde(rename = "account.note")]
    AccountNote(NoteParams),
    /// `account.trade_block`: the account may not trade at a trading post or in the
    /// Marketplace until the block ends (`minutes`; for good without), told the official "blocked
    /// from trading" text when it tries; a trade under way ends; returns
    /// [`Sanctioned`](crate::results::Sanctioned).
    #[serde(rename = "account.trade_block")]
    AccountTradeBlock(BanParams),
    /// `account.trade_unblock`: every trade block of the account in force lifted; returns
    /// [`Lifted`](crate::results::Lifted).
    #[serde(rename = "account.trade_unblock")]
    AccountTradeUnblock(AccountParams),
    /// `access.deny`: no connection is taken from an address or network (or from each address
    /// an account logged in from, as kept) until the ban ends, players online from it logged
    /// off; returns [`Denied`](crate::results::Denied).
    #[serde(rename = "access.deny")]
    AccessDeny(DenyParams),
    /// `access.undeny`: an address ban lifted; returns
    /// [`AddressBanInfo`](crate::results::AddressBanInfo).
    #[serde(rename = "access.undeny")]
    AccessUndeny(UndenyParams),
    /// `access.denied`: the address bans in force, or all, oldest first; returns a list of
    /// [`AddressBanInfo`](crate::results::AddressBanInfo).
    #[serde(rename = "access.denied")]
    AccessDenied(DeniedListParams),
    /// `player.command`: a chat command (`!stamp`, `!drop`, `!pickup` ...) run as an online
    /// account's player, as its `!` line would be; returns
    /// [`CommandReply`](crate::results::CommandReply).
    #[serde(rename = "player.command")]
    PlayerCommand(PlayerCommandParams),
}

/// The longest note on an account, in characters.
pub const NOTE_TEXT_MAX: usize = 500;

/// Parameters of `account.note`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteParams {
    /// The account.
    pub account: AccountRef,
    /// The note, 1 to [`NOTE_TEXT_MAX`] characters.
    pub text: String,
}

/// Parameters of `access.deny`: a network or an account, one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenyParams {
    /// An address (`192.0.2.7`) or a network with its prefix (`192.0.2.0/24`, `2001:db8::/32`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// Each address this account logged in from, as kept (`admin.address_days`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
    /// Why, at most [`SANCTION_REASON_MAX`] characters.
    pub reason: String,
    /// Minutes it lasts, 1 to [`SANCTION_MINUTES_MAX`]; for good when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

/// Parameters of `access.undeny`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UndenyParams {
    /// The ban's id (`access.denied`).
    pub id: u64,
}

/// Parameters of `access.denied`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeniedListParams {
    /// Lifted and ended bans too.
    #[serde(default)]
    pub all: bool,
}

/// Parameters of `player.command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerCommandParams {
    /// The account, online.
    pub account: AccountRef,
    /// The command line, starting with `!` (`!help` lists them).
    pub line: ChatText,
}

/// Checks a network's text: an IPv4 or IPv6 address, with or without a prefix in its range.
///
/// # Errors
///
/// The rule it breaks.
pub fn check_network(text: &str) -> Result<(), InvalidValue> {
    let bad = || {
        InvalidValue::new("network must be an address, or an address and a prefix (192.0.2.0/24)")
    };
    let (address, prefix) = match text.split_once('/') {
        Some((address, prefix)) => (address, Some(prefix)),
        None => (text, None),
    };
    let address: std::net::IpAddr = address.parse().map_err(|_| bad())?;
    let most = if address.is_ipv4() { 32 } else { 128 };
    match prefix.map(str::parse::<u8>) {
        None => Ok(()),
        Some(Ok(prefix)) if prefix <= most => Ok(()),
        Some(_) => Err(bad()),
    }
}

/// The days an unused name is kept by `account.reclaim_names` when not given: a year (WIKI,
/// "Name Reclaim", 2018-01: names unused for over a year were freed).
pub const RECLAIM_DAYS_DEFAULT: u32 = 365;

/// The fewest days `account.reclaim_names` takes (ours: a month, so an active player's name
/// is never taken by a slip).
pub const RECLAIM_DAYS_MIN: u32 = 30;

/// Parameters of `account.rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameParams {
    /// The account.
    pub account: AccountRef,
    /// The new name, 3 to 19 letters, digits or '_' and free of letter case (the game's rules).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Free the name instead: the player chooses one at its next login.
    #[serde(default)]
    pub next_login: bool,
}

/// Parameters of `account.reclaim_names`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReclaimParams {
    /// Days without a login, [`RECLAIM_DAYS_MIN`] and up; [`RECLAIM_DAYS_DEFAULT`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    /// Free the names; without it the accounts are listed only.
    #[serde(default)]
    pub apply: bool,
}

/// The longest reason of a ban, a mute or a kick and outcome of a spam report, in characters.
pub const SANCTION_REASON_MAX: usize = 200;

/// The longest a timed ban or mute lasts, in minutes: a year (ours); longer is for good.
pub const SANCTION_MINUTES_MAX: u32 = 525_600;

/// The latest a `server.shutdown` lands, in seconds: a day (ours).
pub const SHUTDOWN_SECONDS_MAX: u32 = 86_400;

/// `server.shutdown`'s delay without `seconds`: five minutes (ours).
pub const SHUTDOWN_SECONDS_DEFAULT: u32 = 300;

/// Parameters of `account.ban`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BanParams {
    /// The account.
    pub account: AccountRef,
    /// Why, for the history (admins only), at most [`SANCTION_REASON_MAX`] characters.
    pub reason: String,
    /// Minutes it lasts, 1 to [`SANCTION_MINUTES_MAX`]; for good when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

/// A kind of chat a mute covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuteChannelName {
    /// The say channel of the player's world.
    Say,
    /// The world channel.
    World,
    /// Global channels.
    Global,
    /// Club channels.
    Club,
    /// Whispers.
    Whisper,
}

impl MuteChannelName {
    /// Every kind, in the order of their names.
    pub const ALL: [Self; 5] = [
        Self::Say,
        Self::World,
        Self::Global,
        Self::Club,
        Self::Whisper,
    ];

    /// The name as written.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Say => "say",
            Self::World => "world",
            Self::Global => "global",
            Self::Club => "club",
            Self::Whisper => "whisper",
        }
    }
}

/// Parameters of `account.mute`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MuteParams {
    /// The account.
    pub account: AccountRef,
    /// Why, for the history and the player, at most [`SANCTION_REASON_MAX`] characters.
    pub reason: String,
    /// Minutes it lasts, 1 to [`SANCTION_MINUTES_MAX`]; for good when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    /// The one kind of chat it covers; every kind when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<MuteChannelName>,
}

/// Where `session.kick` sends a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KickTo {
    /// Logged off.
    #[default]
    Off,
    /// To the hub.
    Hub,
}

/// Parameters of `session.kick`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KickParams {
    /// The account, online.
    pub account: AccountRef,
    /// Off (the default) or to the hub.
    #[serde(default)]
    pub to: KickTo,
    /// The line the player reads first; the official "You have been kicked from world" line
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<ChatText>,
}

/// Parameters of `reports.list`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportsListParams {
    /// Resolved reports too.
    #[serde(default)]
    pub all: bool,
}

/// Parameters of `reports.resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportResolveParams {
    /// The report's id (`reports.list`).
    pub id: u64,
    /// What came of it, at most [`SANCTION_REASON_MAX`] characters.
    pub outcome: String,
}

/// Parameters of `server.say`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSayParams {
    /// The line.
    pub text: ChatText,
    /// Only this world's players; everyone's when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldRef>,
}

/// Parameters of `server.motd`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotdParams {
    /// The line; absent, the message of the day is cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<ChatText>,
}

/// Parameters of `server.lock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockParams {
    /// Locked (true) or open (false).
    pub on: bool,
}

/// Parameters of `server.shutdown`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShutdownParams {
    /// Seconds until trvd stops, 0 to [`SHUTDOWN_SECONDS_MAX`]; [`SHUTDOWN_SECONDS_DEFAULT`]
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// Exit for the service manager to start trvd again (exit status 75).
    #[serde(default)]
    pub restart: bool,
    /// Call the countdown off instead.
    #[serde(default)]
    pub cancel: bool,
}

/// Parameters of `club.show` and `club.disband`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClubParams {
    /// The club, by id or by name (case aside).
    pub club: String,
}

/// Parameters of `gear.restat`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GearRestatParams {
    /// Write the changes; without it, only report them.
    #[serde(default)]
    pub apply: bool,
}

/// Parameters of `club.purge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClubIdParams {
    /// The disbanded club's id (`club.detached`).
    pub club: u64,
}

/// Parameters of `club.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClubRestoreParams {
    /// The disbanded club's id (`club.detached`).
    pub club: u64,
    /// Its Master: a member of rank 8, its primary club when it has none.
    pub master: AccountRef,
}

/// Most sign-ups one invite takes; ours.
pub const INVITE_USES_MAX: u32 = 1_000;

/// Most days an invite or a setup code lives; ours.
pub const CODE_DAYS_MAX: u32 = 365;

/// Longest note on an invite; libretrv-store's `CODE_NOTE_MAX`.
pub const INVITE_NOTE_MAX: usize = 200;

/// How players sign up (`auth.signup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignupMode {
    /// Nobody signs up; setup codes still set existing accounts' logins.
    Off,
    /// A sign-up needs an invite code.
    Invite,
    /// Anyone may sign up.
    Open,
}

/// Parameters of `auth.signup`: what changes; at least one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthSignupParams {
    /// Off, by invite or open; unchanged when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<SignupMode>,
    /// Each new sign-up waits for an admin's approval; unchanged when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<bool>,
}

/// Parameters of `auth.sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthSessionsParams {
    /// One account's tickets; all when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
}

/// Parameters of `invite.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InviteCreateParams {
    /// Sign-ups it takes, 1 to [`INVITE_USES_MAX`].
    pub uses: u32,
    /// Days it lives, 1 to [`CODE_DAYS_MAX`]; never ends when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    /// Who it is for, at most [`INVITE_NOTE_MAX`] characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The account that invites: each account the invite signs up is its referral, counted for
    /// its Refer-A-Friend badge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inviter: Option<AccountRef>,
}

/// Parameters of `invite.revoke`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InviteRevokeParams {
    /// The code's id (`invite.list`).
    pub id: i64,
}

/// Parameters of `account.setup_code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupCodeParams {
    /// The account.
    pub account: AccountRef,
    /// Days it lives, 1 to [`CODE_DAYS_MAX`]; never ends when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

/// A listing's state as `market.list` shows it: the stored state, an open listing past its end
/// shown as expired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListingStateName {
    /// Up for sale and not ended.
    Open,
    /// Open, but ended: its seller claims it back.
    Expired,
    /// Bought: its seller claims the pay.
    Sold,
    /// Cancelled by an admin: its seller claims it back with its fee.
    Revoked,
}

/// Parameters of `market.list`: either filter may be left out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketListParams {
    /// Only this seller's listings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
    /// Only listings in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ListingStateName>,
}

/// Parameters of `market.cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketCancelParams {
    /// The listing's id, its 36 characters as `market.list` shows it.
    pub listing: String,
}

/// The length of a listing's id (the client's lowercase UUID form).
pub const LISTING_ID_CHARS: usize = 36;

/// Parameters of `garden.age`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GardenAgeParams {
    /// The account whose garden grows.
    pub account: AccountRef,
    /// How many hours its times move back, 1 to [`GARDEN_AGE_MAX`].
    pub hours: u32,
}

/// Parameters of `crafting.skill`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraftingSkillParams {
    /// The account whose skill changes.
    pub account: AccountRef,
    /// The profession by the game's name, case and underscores aside (`gardening`).
    pub profession: String,
    /// The skill.
    pub skill: u32,
}

/// Parameters of `cornerstone.import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CornerstoneImportParams {
    /// The account whose slot takes the build.
    pub account: AccountRef,
    /// The file's name, for the audit.
    pub name: String,
    /// The file's text: the caller reads the file, so trvd never opens a path it is sent.
    pub text: String,
    /// The slot, 0 to 3; the account's selected slot without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
}

/// Parameters of `mob.spawn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobSpawnParams {
    /// The account whose player the mobs stand beside.
    pub account: AccountRef,
    /// The mob, by its `!spawn` name (`mob.list`).
    pub mob: MobName,
    /// How many, 1 to [`MOB_SPAWN_MAX`].
    pub count: u32,
    /// The role they are born as; [`MobRole::Normal`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<MobRole>,
}

/// The reach of `mob.kill` when its parameters name none, in blocks.
pub const MOB_KILL_REACH: f32 = 32.0;

/// Parameters of `mob.kill`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobKillParams {
    /// The account whose player the mobs stand near, and whose kill they are.
    pub account: AccountRef,
    /// How near, in blocks; [`MOB_KILL_REACH`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<f32>,
    /// A dungeon's bosses alone.
    #[serde(default)]
    pub bosses: bool,
}

/// Parameters of `tower.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowerRunParams {
    /// The account whose player goes in.
    pub account: AccountRef,
    /// The room's kit, of the tower's pool.
    pub kit: String,
    /// The floor, from 1, whose Pinnacle follows the room.
    pub floor: u8,
    /// Normal when absent.
    #[serde(default)]
    pub difficulty: TowerDifficulty,
    /// The draw's seed; 0 when absent.
    #[serde(default)]
    pub seed: u64,
}

/// Parameters of `mob.titan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobTitanParams {
    /// The account whose player the Titan stands beside.
    pub account: AccountRef,
    /// The floor, from 1.
    pub floor: u8,
    /// Normal when absent.
    #[serde(default)]
    pub difficulty: TowerDifficulty,
}

/// Parameters of `account.allow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountAllowParams {
    /// Glyph account id from the login ticket (masked in `Debug` and `Display`).
    pub glyph_account_id: GlyphAccountId,
    /// Name shown in tables and logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<DisplayName>,
}

/// Parameters naming one account: `account.deny`, `import.status`, `import.arm`, `import.cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountParams {
    /// The account.
    pub account: AccountRef,
}

/// Parameters of `account.allow_pending`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowPendingParams {
    /// Token from `account.pending`.
    pub token: PendingToken,
    /// Name shown in tables and logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<DisplayName>,
}

/// Parameters of `account.reset_profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountResetProfileParams {
    /// The account whose profile is wiped.
    pub account: AccountRef,
    /// Must be `true`; a guard against wiping a profile by accident.
    pub confirm: bool,
}

/// Parameters of `import.apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportApplyParams {
    /// The account whose staged rows are applied.
    pub account: AccountRef,
    /// How staged rows meet local rows.
    pub mode: MergeMode,
    /// Whether staged cornerstones take part; without it they are never touched.
    pub include_cornerstone: bool,
    /// Report what would change without changing anything.
    pub dry_run: bool,
}

/// Parameters of `import.skip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportSkipParams {
    /// The account, which must be in import state `never`.
    pub account: AccountRef,
    /// Must be `true`; a guard against skipping an account's real first import by accident.
    pub confirm: bool,
}

/// The highest tier `world.create` takes: 15, the zone level of Uber 12 (FACT, the client's zone
/// levels, docs/research/w1-world-change-and-atlas.md section 4).
pub const WORLD_TIER_MAX: u8 = 15;

/// Parameters of `world.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldCreateParams {
    /// Unique world name; absent for the adventure world of a tier, which takes its tier's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<WorldName>,
    /// Hub or adventure world.
    pub kind: WorldKind,
    /// Generation seed; trvd picks one when absent. A world of a tier takes 32 bits of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// The tier of an adventure world made from its tier's recipe, 0 to [`WORLD_TIER_MAX`]: one
    /// world per tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<u8>,
}

/// Parameters of `world.assign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldAssignParams {
    /// The account.
    pub account: AccountRef,
    /// The world its next logins go to; absent for the hub, as without an assignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldRef>,
}

/// Parameters of `world.tp`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldTpParams {
    /// The account whose player moves; it must be in a world.
    pub account: AccountRef,
    /// The world it goes to.
    pub world: WorldRef,
    /// Where in that world, x, y and z; its spawn when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 3]>,
}

/// Parameters of `world.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldResetParams {
    /// The world.
    pub world: WorldRef,
    /// Must be `true`; a guard against accidental resets.
    pub confirm: bool,
}

/// Longest dungeon kit name `world.dungeon_place` takes.
pub const KIT_NAME_MAX: usize = 64;

/// Parameters of `world.zone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldZoneParams {
    /// The world.
    pub world: WorldRef,
    /// The column's x.
    pub x: i32,
    /// The column's z.
    pub z: i32,
}

/// Parameters of `world.dungeon_place`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldDungeonPlaceParams {
    /// The world.
    pub world: WorldRef,
    /// The kit: a kit's name, or `lair`, `recipe` or `dungeon` for one of that class in the
    /// biome's draw.
    pub kit: String,
    /// The column's x and z; near the world's spawn when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[i32; 2]>,
}

/// Parameters of `world.place_object`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldPlaceObjectParams {
    /// The world.
    pub world: WorldRef,
    /// The placeable item (`placeable/chest_community`) or the object it places
    /// (`placeable/chest_community_interactive`).
    pub prefab: PrefabPath,
    /// The block cell, x, y and z.
    pub at: [i32; 3],
    /// Quarter turns, 0 to 3; 0 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<u8>,
}

/// Parameters of `world.regen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldRegenParams {
    /// The world.
    pub world: WorldRef,
    /// The new seed; drawn by trvd when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Must be `true`; a guard against an accidental regeneration.
    pub confirm: bool,
}

/// Parameters of `world.pvp`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldPvpParams {
    /// The world.
    pub world: WorldRef,
    /// PvP on (`true`) or off.
    pub enabled: bool,
}

/// Parameters of `world.protection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldProtectionParams {
    /// The world.
    pub world: WorldRef,
    /// Protection on (`true`, the official state) or off.
    pub enabled: bool,
}

/// Parameters of `world.protect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldProtectParams {
    /// The world.
    pub world: WorldRef,
    /// The protected box.
    pub aabb: Aabb,
    /// Free-text label (1–64 characters, no control characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Parameters of `world.unprotect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldUnprotectParams {
    /// The world the area belongs to.
    pub world: WorldRef,
    /// The area to remove.
    pub area_id: AreaId,
}

/// Parameters naming one world: `world.areas`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldParams {
    /// The world.
    pub world: WorldRef,
}

/// Parameters of `puppet.add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PuppetAddParams {
    /// The local account the puppet plays: allowed, and not in a world.
    pub account: AccountRef,
    /// The world it enters; the hub when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldRef>,
    /// The name shown to the others when it is visible; the account's display name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<DisplayName>,
    /// Whether the real players of its world see it; `false` when absent, and a hidden puppet is
    /// never shown to them.
    #[serde(default)]
    pub visible: bool,
}

/// Parameters naming one puppet: `puppet.status`, `puppet.remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PuppetParams {
    /// Puppet id, from `puppet.add` or `puppet.list`.
    pub puppet: u32,
}

/// Parameters of `inventory.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryGrantParams {
    /// The account whose player gets the items.
    pub account: AccountRef,
    /// The item's prefab.
    pub prefab: PrefabPath,
    /// How many, 1 to [`GRANT_MAX`].
    pub count: u32,
}

/// Parameters of `inventory.remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryRemoveParams {
    /// The account whose player loses the items.
    pub account: AccountRef,
    /// The container.
    pub container: ContainerName,
    /// The slot, from 0.
    pub slot: u32,
    /// How many; the whole stack when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// Parameters of `gear.grant`. Each value left out is rolled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GearGrantParams {
    /// The account whose player gets the piece.
    pub account: AccountRef,
    /// The equipment prefab; a random loot piece when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefab: Option<PrefabPath>,
    /// The kind of the random piece, without a prefab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_type: Option<GearType>,
    /// The rarity, 0 (Common) to [`RARITY_MAX`] (Mystic5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<u32>,
    /// The level, 0 to [`GEAR_LEVEL_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    /// Stats, at most [`GIVEN_STATS_MAX`], each at most once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<StatGiven>,
    /// The style, one of the loot pools' of the piece's item type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<StyleName>,
    /// Skip the game's rules (an admin's override, `--force`): stats a piece or gem does not
    /// roll, amounts outside the ranges, a fixed piece's rarity, more stats than it holds and a
    /// style of another type are taken as given. Encoding bounds still hold.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
}

/// Parameters of `gem.grant`. Each value left out is rolled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemGrantParams {
    /// The account whose player gets the gem.
    pub account: AccountRef,
    /// The gem prefab; else the gem is chosen by `element`, `size`, `ability` and `tier`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefab: Option<PrefabPath>,
    /// The element, without a prefab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<GemElement>,
    /// Plain or empowered, without a prefab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<GemSize>,
    /// An empowered gem's ability, without a prefab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ability: Option<GemAbility>,
    /// The tier, at most [`GEM_TIER_MAX`]: with a prefab, the tier the gem gets instead of the
    /// prefab's; without, the tier of the gem chosen (its 0x2D2 tier or the one its name gives).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<u32>,
    /// The level, 1 to [`GEM_LEVEL_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    /// Stats, at most [`GIVEN_STATS_MAX`], each at most once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<StatGiven>,
    /// Skip the game's rules (an admin's override, `--force`): stats a piece or gem does not
    /// roll, amounts outside the ranges, a fixed piece's rarity, more stats than it holds and a
    /// style of another type are taken as given. Encoding bounds still hold.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
}

/// Parameters of `xp.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XpGrantParams {
    /// The account whose player gets the experience.
    pub account: AccountRef,
    /// How much, 1 to [`XP_GRANT_MAX`].
    pub amount: u32,
    /// The class, by its file stem; the active class when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<ClassName>,
}

/// Parameters of `level.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelSetParams {
    /// The account whose player's class changes.
    pub account: AccountRef,
    /// The level, 1 to [`CLASS_LEVEL_MAX`].
    pub level: u32,
    /// The class, by its file stem; the active class when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<ClassName>,
}

/// Parameters of `subclass.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubclassSetParams {
    /// The account whose player's class changes.
    pub account: AccountRef,
    /// The class, by its file stem.
    pub class: ClassName,
    /// The subclass, by its file stem; none clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subclass: Option<ClassName>,
}

/// Parameters of `progression.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressionSetParams {
    /// The account whose status changes.
    pub account: AccountRef,
    /// The system, by name (`standard` is the star chart).
    pub system: String,
    /// The node, by its id in the system's files.
    pub node: String,
    /// What to do with it.
    pub action: ProgressionAction,
}

/// What `progression.set` does with its node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressionAction {
    /// Unlocked, as its keys would unlock it.
    Unlock,
    /// Upgraded, as a sphere would light it, its effects worn; no gate is asked (its node need not
    /// be open nor its parent held).
    Upgrade,
    /// Neither, with the upgrades held under it; a root held from the status's creation is
    /// refused.
    Clear,
}

/// Parameters of `mastery.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MasteryGrantParams {
    /// The account whose player gets the experience.
    pub account: AccountRef,
    /// How much, 1 to [`MASTERY_GRANT_MAX`].
    pub amount: u32,
    /// Which track; TRV mastery when left out.
    #[serde(default, skip_serializing_if = "MasteryTrackName::is_trv")]
    pub track: MasteryTrackName,
}

/// A mastery track an admin changes (`mastery.grant`, `mastery.set`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MasteryTrackName {
    /// TRV mastery.
    #[default]
    Trv,
    /// Geode mastery (levels 0 to 100).
    Geode,
    /// Battle Level, the PvP track (levels 0 to 50).
    Battle,
}

impl MasteryTrackName {
    /// Whether it is TRV mastery, which the wire leaves out.
    #[must_use]
    pub fn is_trv(&self) -> bool {
        *self == Self::Trv
    }
}

/// Parameters of `mastery.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MasterySetParams {
    /// The account whose player's mastery changes.
    pub account: AccountRef,
    /// The level, 0 to [`MASTERY_LEVEL_MAX`] (the track's highest at most).
    pub level: u32,
    /// Which track; TRV mastery when left out.
    #[serde(default, skip_serializing_if = "MasteryTrackName::is_trv")]
    pub track: MasteryTrackName,
}

/// Parameters of `account.privilege`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountPrivilegeParams {
    /// The account.
    pub account: AccountRef,
    /// A player, staff or a developer.
    pub level: PrivilegeName,
}

/// A privilege an admin gives an account (`account.privilege`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivilegeName {
    /// A player's, 100 (OBSERVED, the official entry).
    Player,
    /// Staff, 400 (FACT, the client's gates).
    Staff,
    /// A developer, 1000: the client sends the extended `/club` commands (`setrankname`,
    /// `setzonerestricttype`, `setzonerestrictplayer`) only from 1000 up (FACT `FUN_140485b90`).
    Developer,
}

/// Parameters of `account.collections`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountCollectionsParams {
    /// The account.
    pub account: AccountRef,
    /// The switch on (`all`) or off (`earned`).
    pub mode: CollectionsMode,
}

/// Whether an account owns every collectable, for testing, or what it earned
/// (`account.collections`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionsMode {
    /// What the game gives every player and what the account earned: every account's, unless
    /// an admin turned the switch on.
    #[default]
    Earned,
    /// Every collectable but the recipes and the badges play earns: an admin's test switch.
    All,
}

impl CollectionsMode {
    /// The name on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Earned => "earned",
            Self::All => "all",
        }
    }
}

/// Parameters of `wallet.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletGrantParams {
    /// The account.
    pub account: AccountRef,
    /// Credits or cubits.
    pub currency: CurrencyName,
    /// How much, given above 0 and taken below it, at most [`WALLET_GRANT_MAX`] either way.
    pub amount: i64,
}

/// Parameters of `store.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreGrantParams {
    /// The account.
    pub account: AccountRef,
    /// The product's id (`TROVE_SOLARION_FLARE_PACK`), when not `entitlement`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// The named list's id (`TROVE_PATRON`), when not `product`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entitlement: Option<String>,
}

/// Parameters of `claims.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimsGrantParams {
    /// The account.
    pub account: AccountRef,
    /// The template's key (`tome_flux`), when not `item`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The item of an ad-hoc claim, when not `key`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<PrefabPath>,
    /// How many of `item`, 1 to [`GRANT_MAX`]; 1 without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// The ad-hoc claim's text, an `$AdHocClaim_` text's end (`GiftFromTrove` without it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Parameters of `daily.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailySetParams {
    /// The account.
    pub account: AccountRef,
    /// Its stars, 0 to [`DAILY_STARS_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stars: Option<u32>,
    /// Its fills done today, 0 to [`DAILY_FILLS_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<u32>,
    /// Whether its day starts anew first, as at 11:00 UTC.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_day: bool,
    /// Its New Player day, 1 to [`LOGIN_DAY_MAX`], unlocked and waiting; 0 starts the days anew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_day: Option<u32>,
}

/// Parameters of `challenge.start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChallengeStartParams {
    /// The challenge's key, one of the rotation's (`challenge.show`), e.g. `candy_quest`.
    pub key: String,
    /// How long it runs, 1 to [`CHALLENGE_MINUTES_MAX`]; a scheduled run's 20 without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

/// Parameters of `pvp.open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpOpenParams {
    /// The mode's key, e.g. `teamdm_3v3`.
    pub mode: String,
    /// The PvP map, an archive file's stem (`e_g_pvp_arena[teekaym]`); the data's without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    /// The kills that win, 1 to [`PVP_KILLS_MAX`]; the mode's without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kills: Option<u32>,
    /// The longest play, 1 to [`PVP_MINUTES_MAX`] minutes; the data's without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

/// Parameters of `tome.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TomeSetParams {
    /// The account.
    pub account: AccountRef,
    /// The charge of the tome on its bar, 0 to [`TOME_CHARGE_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge: Option<u32>,
    /// The auto-use item's charge, 0 to [`TOME_CHARGE_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<u32>,
    /// Whether every tome asleep wakes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
}

/// Parameters of `rested.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestedSetParams {
    /// The account.
    pub account: AccountRef,
    /// The minutes its pool holds, 0 to [`RESTED_MINUTES_MAX`], at most its full size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

/// Parameters of `adventures.grant` and `adventures.complete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdventureParams {
    /// The account.
    pub account: AccountRef,
    /// The adventure's id: `adv_geode_gabbro_interact_critter`.
    pub id: String,
}

/// Parameters of `goldenthread.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenThreadParams {
    /// The account.
    pub account: AccountRef,
    /// The last step done: its id (`golden_thread_09_metric`), or its number as the ids spell it
    /// (`09`, the thread's first step of that number).
    pub step: String,
}

/// Parameters of `badges.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BadgesGrantParams {
    /// The account.
    pub account: AccountRef,
    /// The badge group: `boxesopened_badge`.
    pub group: String,
    /// The tier's rank, 0 Bronze to 6 Trovium.
    pub rank: i64,
}

/// The most days `titles.grant` gives a name colour for.
pub const NAME_COLOUR_DAYS_MAX: u32 = 3_650;

/// Parameters of `titles.grant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitlesGrantParams {
    /// The account.
    pub account: AccountRef,
    /// The title's id in the world's `TitleService` (`metric_enemykills_1`), or `all`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A name colour, `KPlayerTitleColorType` 1 (Loyalty) to 9 (FishyBlue).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<i64>,
    /// How many days the name colour lasts, 1 to [`NAME_COLOUR_DAYS_MAX`]; 7 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    /// Whether the title and the colour are taken instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove: bool,
}

/// Parameters of `boards.show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardsShowParams {
    /// The board's id in the install's leaderboards; the Shadow Tower's are negative.
    pub board: i64,
    /// Whether the period shown is the one that ended last.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub last: bool,
}

/// Parameters of `boards.clear`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardsClearParams {
    /// The board.
    pub board: i64,
    /// The account whose score goes; none for every account's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
}

/// Parameters of `metrics.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsSetParams {
    /// The account.
    pub account: AccountRef,
    /// The counter: its `KPlayerMetric` name or number, or `DragonSouls` and a dragon.
    pub metric: String,
    /// Its value.
    pub value: i64,
}

/// A currency of the store (`wallet.grant`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurrencyName {
    /// Credits, the store's `TWC` (OBSERVED).
    Credits,
    /// Cubits, the store's `TWP` (OBSERVED).
    Cubits,
}

/// Parameters of `collection.grant` and `collection.remove`: a collectable by its prefab, or with
/// `kind` alone every one of that kind; both, the prefab, which must be of that kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionParams {
    /// The account whose collections change.
    pub account: AccountRef,
    /// The collectable, by its key: a prefab path (`collections/mount/...`, or `recipes/<id>` for
    /// a recipe), a style's blueprint name or a skin's stem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefab: Option<CollectableKey>,
    /// The kind: every collectable of it without `prefab` (for recipes, every one that needs
    /// unlocking).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CollectionKindName>,
}

/// Parameters of `collection.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionListParams {
    /// The account.
    pub account: AccountRef,
    /// One kind; every kind without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CollectionKindName>,
}

impl GearGrantParams {
    fn check(&self) -> Result<(), InvalidValue> {
        if self.prefab.is_some() && self.item_type.is_some() {
            return Err(InvalidValue::new(
                "give a prefab or an item type for a random piece, not both",
            ));
        }
        if self.rarity.is_some_and(|rarity| rarity > RARITY_MAX) {
            return Err(InvalidValue::new(format!(
                "rarity must be between 0 and {RARITY_MAX}"
            )));
        }
        if self.level.is_some_and(|level| level > GEAR_LEVEL_MAX) {
            return Err(InvalidValue::new(format!(
                "level must be between 0 and {GEAR_LEVEL_MAX}"
            )));
        }
        check_stats(&self.stats)
    }
}

impl GemGrantParams {
    fn check(&self) -> Result<(), InvalidValue> {
        if self.prefab.is_some()
            && (self.element.is_some() || self.size.is_some() || self.ability.is_some())
        {
            return Err(InvalidValue::new(
                "give a prefab or an element, size and ability, not both",
            ));
        }
        if self.ability.is_some() && self.size == Some(GemSize::Small) {
            return Err(InvalidValue::new("only an empowered gem has an ability"));
        }
        if self.tier.is_some_and(|tier| tier > GEM_TIER_MAX)
            || self
                .level
                .is_some_and(|level| !(1..=GEM_LEVEL_MAX).contains(&level))
        {
            return Err(InvalidValue::new(format!(
                "tier must be at most {GEM_TIER_MAX} and level between 1 and {GEM_LEVEL_MAX}"
            )));
        }
        check_stats(&self.stats)
    }
}

/// At most [`GIVEN_STATS_MAX`] stats, none twice, each amount above 0.
fn check_stats(stats: &[StatGiven]) -> Result<(), InvalidValue> {
    if stats.len() > GIVEN_STATS_MAX {
        return Err(InvalidValue::new(format!(
            "at most {GIVEN_STATS_MAX} stats are given"
        )));
    }
    for (index, given) in stats.iter().enumerate() {
        given.check()?;
        if stats[..index].iter().any(|other| other.stat == given.stat) {
            return Err(InvalidValue::new(format!("{} is given twice", given.stat)));
        }
    }
    Ok(())
}

/// Which items `item.search` looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemSearchKind {
    /// Every item.
    #[default]
    Any,
    /// What `gear.grant` rolls (the items with gear stats).
    Gear,
    /// The gems.
    Gem,
    /// What a player equips.
    Equipment,
    /// What a player's containers hold, that `inventory.grant` gives (not the bar's
    /// collectables and abilities).
    Holdable,
}

/// Parameters of `item.search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemSearchParams {
    /// The words to find.
    pub query: ItemQuery,
    /// Which items.
    #[serde(default)]
    pub kind: ItemSearchKind,
    /// At most this many matches, 1 to [`ITEM_SEARCH_MAX`]; 50 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Parameters of `puppet.act`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PuppetActParams {
    /// Puppet id.
    pub puppet: u32,
    /// What it does.
    pub action: PuppetAction,
}

/// What a puppet is told to do (`puppet.act`), tagged by `kind`: `{"kind": "goto", "x": 10.5,
/// "y": 0, "z": -3}`, `{"kind": "stop"}`.
///
/// Points are in blocks, each coordinate within [`PUPPET_COORDINATE_MAX`] of 0. Angles are in
/// degrees, yaw 0 facing +z and 90 facing +x, as the client's `SetInput` yaw. `Display` gives the
/// bare name ([`PuppetAction::name`]), which is all that trvd logs of an action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", from = "ActionWire")]
pub enum PuppetAction {
    /// Walk to a point.
    Goto {
        /// East-west coordinate.
        x: f32,
        /// Height.
        y: f32,
        /// North-south coordinate.
        z: f32,
    },
    /// Stand at a point at once.
    Teleport {
        /// East-west coordinate.
        x: f32,
        /// Height.
        y: f32,
        /// North-south coordinate.
        z: f32,
    },
    /// Turn to a yaw.
    Face {
        /// The yaw, any finite angle.
        yaw_degrees: f32,
    },
    /// Stop walking, attacking and fighting.
    Stop,
    /// Hold the basic attack for a while, swinging where it faces.
    Attack {
        /// How long, [`PUPPET_ATTACK_MIN_SECONDS`] to [`PUPPET_ATTACK_MAX_SECONDS`].
        seconds: f32,
    },
    /// Use a class ability once: without a path, the bar's class ability, struck at once; with
    /// one, the inputs a real client sends for that ability of its bar.
    Ability {
        /// The ability's prefab path, as its bar names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PrefabPath>,
        /// Where it aims, `[x, y, z]`; ahead of it when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aim: Option<[f32; 3]>,
    },
    /// Shoot once where it faces.
    Shoot,
    /// Seek the nearest living mob it was shown and fight it, then the next, until told to stop.
    Fight,
    /// Walk after an entity (a player or a mob), or a player by name.
    Follow {
        /// The entity's id in the puppet's world, or the name a player there is shown under.
        entity: EntityRef,
    },
    /// Spawn mobs beside it, as an admin's `!spawn <mob> <count>`.
    Spawn {
        /// The mob, by its `!spawn` name.
        mob: MobName,
        /// How many, 1 to [`PUPPET_SPAWN_MAX`].
        count: u32,
    },
    /// Remove the spawned mobs of its world, as `!despawn`.
    Despawn,
    /// Bring a floor's Titan beside it, as an admin's `!titan <floor> <difficulty>`.
    Titan {
        /// The floor, from 1.
        floor: u8,
        /// Normal when absent.
        difficulty: TowerDifficulty,
    },
    /// Say a chat line to the real players of its world.
    Say {
        /// The line. trvd never logs it.
        text: ChatText,
        /// The channel; `say` when absent.
        #[serde(default)]
        channel: ChatChannel,
    },
    /// Jump where it stands.
    Jump,
    /// Play an emote where it stands.
    Emote {
        /// The emote.
        emote: Emote,
    },
    /// Switch to a class, by its file stem, granting it to the puppet's account first when it
    /// does not own it.
    Class {
        /// The class.
        class: ClassName,
    },
    /// Walk about at random within a radius of where it stands, until told otherwise.
    Wander {
        /// The radius, in blocks, above 0 and at most [`PUPPET_WANDER_MAX`].
        radius: f32,
    },
    /// Equip the first piece of a prefab it holds, as the client's `EquipItem` does.
    Equip {
        /// The piece's prefab.
        prefab: PrefabPath,
    },
    /// Go to another world, as a world change takes a player there: out of its world, into the
    /// other's at its spawn, keeping its id.
    World {
        /// The world, by id or name.
        world: WorldRef,
    },
    /// Put a style over its gear, at its class and the style's item type, as the collections
    /// window's `Equip (0, name)` does.
    Style {
        /// The style.
        style: StyleName,
    },
    /// Take a style off its gear, as `UnequipAppearanceServer` does.
    Unstyle {
        /// The style.
        style: StyleName,
    },
    /// Put a costume of its class or a secondary skin on, by the skin's stem, as `EquipSkin`
    /// does.
    Costume {
        /// The skin.
        costume: StyleName,
    },
    /// Take a costume or a secondary skin off, as `UnequipSkin` does.
    Uncostume {
        /// The skin.
        costume: StyleName,
    },
    /// Choose a collectable of a kind for its bar (an ally, a mount, ...), as the collections
    /// window's `Equip` does.
    Choose {
        /// The kind.
        collection: CollectionKindName,
        /// The collectable, by its prefab path.
        prefab: PrefabPath,
    },
    /// Take the kind's collectable off its bar, as the collections window's `Unequip` does.
    Unchoose {
        /// The kind.
        collection: CollectionKindName,
        /// The collectable, by its prefab path.
        prefab: PrefabPath,
    },
}

/// The wire form [`PuppetAction`] decodes from. Its actions without arguments are empty structs
/// rather than units because serde ignores the extra members of an internally tagged unit
/// variant: `{"kind": "stop", "x": 1}` is refused like an unknown field elsewhere.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ActionWire {
    Goto {
        x: f32,
        y: f32,
        z: f32,
    },
    Teleport {
        x: f32,
        y: f32,
        z: f32,
    },
    Face {
        yaw_degrees: f32,
    },
    Stop {},
    Attack {
        seconds: f32,
    },
    Ability {
        #[serde(default)]
        path: Option<PrefabPath>,
        #[serde(default)]
        aim: Option<[f32; 3]>,
    },
    Shoot {},
    Fight {},
    Follow {
        entity: EntityRef,
    },
    Spawn {
        mob: MobName,
        count: u32,
    },
    Despawn {},
    Titan {
        floor: u8,
        #[serde(default)]
        difficulty: TowerDifficulty,
    },
    Say {
        text: ChatText,
        #[serde(default)]
        channel: ChatChannel,
    },
    Jump {},
    Emote {
        emote: Emote,
    },
    Class {
        class: ClassName,
    },
    Wander {
        radius: f32,
    },
    Equip {
        prefab: PrefabPath,
    },
    World {
        world: WorldRef,
    },
    Style {
        style: StyleName,
    },
    Unstyle {
        style: StyleName,
    },
    Costume {
        costume: StyleName,
    },
    Uncostume {
        costume: StyleName,
    },
    Choose {
        collection: CollectionKindName,
        prefab: PrefabPath,
    },
    Unchoose {
        collection: CollectionKindName,
        prefab: PrefabPath,
    },
}

impl From<ActionWire> for PuppetAction {
    fn from(wire: ActionWire) -> Self {
        match wire {
            ActionWire::Goto { x, y, z } => Self::Goto { x, y, z },
            ActionWire::Teleport { x, y, z } => Self::Teleport { x, y, z },
            ActionWire::Face { yaw_degrees } => Self::Face { yaw_degrees },
            ActionWire::Stop {} => Self::Stop,
            ActionWire::Attack { seconds } => Self::Attack { seconds },
            ActionWire::Ability { path, aim } => Self::Ability { path, aim },
            ActionWire::Shoot {} => Self::Shoot,
            ActionWire::Fight {} => Self::Fight,
            ActionWire::Follow { entity } => Self::Follow { entity },
            ActionWire::Spawn { mob, count } => Self::Spawn { mob, count },
            ActionWire::Despawn {} => Self::Despawn,
            ActionWire::Titan { floor, difficulty } => Self::Titan { floor, difficulty },
            ActionWire::Say { text, channel } => Self::Say { text, channel },
            ActionWire::Jump {} => Self::Jump,
            ActionWire::Emote { emote } => Self::Emote { emote },
            ActionWire::Class { class } => Self::Class { class },
            ActionWire::Wander { radius } => Self::Wander { radius },
            ActionWire::Equip { prefab } => Self::Equip { prefab },
            ActionWire::World { world } => Self::World { world },
            ActionWire::Style { style } => Self::Style { style },
            ActionWire::Unstyle { style } => Self::Unstyle { style },
            ActionWire::Costume { costume } => Self::Costume { costume },
            ActionWire::Uncostume { costume } => Self::Uncostume { costume },
            ActionWire::Choose { collection, prefab } => Self::Choose { collection, prefab },
            ActionWire::Unchoose { collection, prefab } => Self::Unchoose { collection, prefab },
        }
    }
}

impl PuppetAction {
    /// The action's wire name (`goto`, `stop`, ...).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Goto { .. } => "goto",
            Self::Teleport { .. } => "teleport",
            Self::Face { .. } => "face",
            Self::Stop => "stop",
            Self::Attack { .. } => "attack",
            Self::Ability { .. } => "ability",
            Self::Shoot => "shoot",
            Self::Fight => "fight",
            Self::Follow { .. } => "follow",
            Self::Spawn { .. } => "spawn",
            Self::Despawn => "despawn",
            Self::Titan { .. } => "titan",
            Self::Say { .. } => "say",
            Self::Jump => "jump",
            Self::Emote { .. } => "emote",
            Self::Class { .. } => "class",
            Self::Wander { .. } => "wander",
            Self::Equip { .. } => "equip",
            Self::World { .. } => "world",
            Self::Style { .. } => "style",
            Self::Unstyle { .. } => "unstyle",
            Self::Costume { .. } => "costume",
            Self::Uncostume { .. } => "uncostume",
            Self::Choose { .. } => "choose",
            Self::Unchoose { .. } => "unchoose",
        }
    }

    /// Checks the ranges the types cannot express: finite coordinates within
    /// [`PUPPET_COORDINATE_MAX`] of 0, a finite yaw, an attack of [`PUPPET_ATTACK_MIN_SECONDS`]
    /// to [`PUPPET_ATTACK_MAX_SECONDS`], a spawn of 1 to [`PUPPET_SPAWN_MAX`] mobs, a Titan's
    /// floor from 1, a wander radius above 0 and at most [`PUPPET_WANDER_MAX`], an ability's aim
    /// only with its path.
    ///
    /// # Errors
    ///
    /// The violated rule, without the value.
    pub fn check(&self) -> Result<(), InvalidValue> {
        match self {
            Self::Ability {
                path: None,
                aim: Some(_),
            } => Err(InvalidValue::new("an aim goes with an ability's path")),
            Self::Goto { x, y, z }
            | Self::Teleport { x, y, z }
            | Self::Ability {
                aim: Some([x, y, z]),
                ..
            } => check_position(&[*x, *y, *z]),
            Self::Face { yaw_degrees } if !yaw_degrees.is_finite() => {
                Err(InvalidValue::new("yaw_degrees must be a finite angle"))
            }
            Self::Attack { seconds }
                if !(PUPPET_ATTACK_MIN_SECONDS..=PUPPET_ATTACK_MAX_SECONDS).contains(seconds) =>
            {
                Err(InvalidValue::new(format!(
                    "seconds must be between {PUPPET_ATTACK_MIN_SECONDS} and \
                     {PUPPET_ATTACK_MAX_SECONDS}"
                )))
            }
            Self::Spawn { count, .. } if !(1..=PUPPET_SPAWN_MAX).contains(count) => Err(
                InvalidValue::new(format!("count must be between 1 and {PUPPET_SPAWN_MAX}")),
            ),
            Self::Titan { floor: 0, .. } => Err(InvalidValue::new("floor must be at least 1")),
            Self::Wander { radius } if !(*radius > 0.0 && *radius <= PUPPET_WANDER_MAX) => {
                Err(InvalidValue::new(format!(
                    "radius must be above 0 and at most {PUPPET_WANDER_MAX}"
                )))
            }
            _ => Ok(()),
        }
    }
}

impl fmt::Display for PuppetAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Parameters of `telemetry.report`; each may be left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TelemetryReportParams {
    /// What to report beside the summary.
    pub section: TelemetrySection,
    /// How far back.
    pub window: TelemetryWindow,
    /// With `calls`, also the calls the client can send that the window never saw.
    pub all: bool,
    /// With `calls`, only the calls trvd left unanswered.
    pub unanswered: bool,
}

/// The part of `telemetry.report` asked for, beside its summary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetrySection {
    /// The summary alone.
    #[default]
    Summary,
    /// Client calls and the requests the client waits on.
    Calls,
    /// Potential issues and their samples.
    Issues,
    /// Use counts and histograms.
    Usage,
}

impl TelemetrySection {
    /// Its name on the wire.
    pub fn name(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Calls => "calls",
            Self::Issues => "issues",
            Self::Usage => "usage",
        }
    }
}

/// How far back `telemetry.report` reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TelemetryWindow {
    /// The last hour.
    #[serde(rename = "1h")]
    Hour,
    /// The last day.
    #[default]
    #[serde(rename = "24h")]
    Day,
    /// The last week.
    #[serde(rename = "7d")]
    Week,
    /// The last 30 days.
    #[serde(rename = "30d")]
    Month,
    /// Everything kept.
    #[serde(rename = "all")]
    All,
}

impl TelemetryWindow {
    /// Its name on the wire.
    pub fn name(self) -> &'static str {
        match self {
            Self::Hour => "1h",
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::All => "all",
        }
    }

    /// Its length in seconds; `None` for everything.
    pub fn seconds(self) -> Option<u64> {
        match self {
            Self::Hour => Some(3_600),
            Self::Day => Some(86_400),
            Self::Week => Some(7 * 86_400),
            Self::Month => Some(30 * 86_400),
            Self::All => None,
        }
    }
}

/// Parameters of `telemetry.export`; the window may be left out (the last week).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryExportParams {
    /// How far back.
    #[serde(default = "TelemetryExportParams::default_window")]
    pub window: TelemetryWindow,
}

impl TelemetryExportParams {
    fn default_window() -> TelemetryWindow {
        TelemetryWindow::Week
    }
}

impl Default for TelemetryExportParams {
    fn default() -> Self {
        Self {
            window: Self::default_window(),
        }
    }
}

/// Parameters of `audit.tail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditTailParams {
    /// Number of rows, 1 to [`AUDIT_TAIL_MAX`].
    pub n: u32,
    /// Only rows whose action starts with this prefix (e.g. `import.`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_prefix: Option<String>,
}

impl Request {
    /// The method name as it appears on the wire (one of [`METHODS`]).
    pub fn method(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::ServerMetrics => "server.metrics",
            Self::ServerNet => "server.net",
            Self::TelemetryReport(_) => "telemetry.report",
            Self::TelemetryExport(_) => "telemetry.export",
            Self::AccountList => "account.list",
            Self::AccountAllow(_) => "account.allow",
            Self::AccountDeny(_) => "account.deny",
            Self::AccountPending => "account.pending",
            Self::AccountAllowPending(_) => "account.allow_pending",
            Self::AccountResetProfile(_) => "account.reset_profile",
            Self::ImportStatus(_) => "import.status",
            Self::ImportArm(_) => "import.arm",
            Self::ImportCancel(_) => "import.cancel",
            Self::ImportApply(_) => "import.apply",
            Self::ImportSkip(_) => "import.skip",
            Self::WorldList => "world.list",
            Self::WorldCreate(_) => "world.create",
            Self::WorldReset(_) => "world.reset",
            Self::WorldProtect(_) => "world.protect",
            Self::WorldUnprotect(_) => "world.unprotect",
            Self::WorldAreas(_) => "world.areas",
            Self::WorldPvp(_) => "world.pvp",
            Self::WorldProtection(_) => "world.protection",
            Self::WorldAssign(_) => "world.assign",
            Self::WorldTp(_) => "world.tp",
            Self::WorldZone(_) => "world.zone",
            Self::WorldDungeons(_) => "world.dungeons",
            Self::WorldDungeonPlace(_) => "world.dungeon_place",
            Self::WorldPlaceObject(_) => "world.place_object",
            Self::WorldRegen(_) => "world.regen",
            Self::PuppetAdd(_) => "puppet.add",
            Self::PuppetList => "puppet.list",
            Self::PuppetStatus(_) => "puppet.status",
            Self::PuppetAct(_) => "puppet.act",
            Self::PuppetRemove(_) => "puppet.remove",
            Self::InventoryGrant(_) => "inventory.grant",
            Self::InventoryRemove(_) => "inventory.remove",
            Self::InventoryList(_) => "inventory.list",
            Self::GearGrant(_) => "gear.grant",
            Self::GearRestat(_) => "gear.restat",
            Self::GemGrant(_) => "gem.grant",
            Self::XpGrant(_) => "xp.grant",
            Self::LevelSet(_) => "level.set",
            Self::SubclassSet(_) => "subclass.set",
            Self::ProgressionShow(_) => "progression.show",
            Self::ProgressionSet(_) => "progression.set",
            Self::MasteryGrant(_) => "mastery.grant",
            Self::MasterySet(_) => "mastery.set",
            Self::AccountPrivilege(_) => "account.privilege",
            Self::AccountCollections(_) => "account.collections",
            Self::WalletGrant(_) => "wallet.grant",
            Self::StoreGrant(_) => "store.grant",
            Self::ClaimsList(_) => "claims.list",
            Self::ClaimsGrant(_) => "claims.grant",
            Self::MetricsShow(_) => "metrics.show",
            Self::MetricsSet(_) => "metrics.set",
            Self::BadgesList(_) => "badges.list",
            Self::BadgesGrant(_) => "badges.grant",
            Self::TitlesList(_) => "titles.list",
            Self::TitlesGrant(_) => "titles.grant",
            Self::AdventuresShow(_) => "adventures.show",
            Self::AdventuresGrant(_) => "adventures.grant",
            Self::AdventuresComplete(_) => "adventures.complete",
            Self::GoldenThreadShow(_) => "goldenthread.show",
            Self::GoldenThreadSet(_) => "goldenthread.set",
            Self::GoldenThreadReset(_) => "goldenthread.reset",
            Self::BoardsShow(_) => "boards.show",
            Self::BoardsClear(_) => "boards.clear",
            Self::DailySet(_) => "daily.set",
            Self::TomeSet(_) => "tome.set",
            Self::RestedSet(_) => "rested.set",
            Self::ChallengeShow => "challenge.show",
            Self::ChallengeStart(_) => "challenge.start",
            Self::ChallengeStop => "challenge.stop",
            Self::PvpOpen(_) => "pvp.open",
            Self::PvpShow => "pvp.show",
            Self::CollectionGrant(_) => "collection.grant",
            Self::CollectionRemove(_) => "collection.remove",
            Self::CollectionList(_) => "collection.list",
            Self::ItemSearch(_) => "item.search",
            Self::AuditTail(_) => "audit.tail",
            Self::MobList => "mob.list",
            Self::MobSpawn(_) => "mob.spawn",
            Self::MobTitan(_) => "mob.titan",
            Self::MobDespawn(_) => "mob.despawn",
            Self::MobKill(_) => "mob.kill",
            Self::TowerRun(_) => "tower.run",
            Self::PlayerWhere(_) => "player.where",
            Self::CornerstoneImport(_) => "cornerstone.import",
            Self::GardenList(_) => "garden.list",
            Self::GardenAge(_) => "garden.age",
            Self::CraftingSkill(_) => "crafting.skill",
            Self::TradeList => "trade.list",
            Self::MarketList(_) => "market.list",
            Self::MarketCancel(_) => "market.cancel",
            Self::ServerReload => "server.reload",
            Self::AccountSnapshots(_) => "account.snapshots",
            Self::AccountRestore(_) => "account.restore",
            Self::AccountExport(_) => "account.export",
            Self::AccountDelete(_) => "account.delete",
            Self::EconomyFlow(_) => "economy.flow",
            Self::TradeHistory(_) => "trade.history",
            Self::ClaimsGrantAll(_) => "claims.grant_all",
            Self::ClubList => "club.list",
            Self::ClubShow(_) => "club.show",
            Self::ClubDisband(_) => "club.disband",
            Self::ClubDetached => "club.detached",
            Self::ClubRestore(_) => "club.restore",
            Self::ClubPurge(_) => "club.purge",
            Self::AuthTicket(_) => "auth.ticket",
            Self::AuthRevoke(_) => "auth.revoke",
            Self::AuthStatus => "auth.status",
            Self::AuthSignup(_) => "auth.signup",
            Self::AuthSessions(_) => "auth.sessions",
            Self::InviteCreate(_) => "invite.create",
            Self::InviteList => "invite.list",
            Self::InviteRevoke(_) => "invite.revoke",
            Self::RedeemCreate(_) => "redeem.create",
            Self::AccountSetupCode(_) => "account.setup_code",
            Self::AccountBan(_) => "account.ban",
            Self::AccountUnban(_) => "account.unban",
            Self::AccountMute(_) => "account.mute",
            Self::AccountUnmute(_) => "account.unmute",
            Self::AccountSanctions(_) => "account.sanctions",
            Self::SessionKick(_) => "session.kick",
            Self::ReportsList(_) => "reports.list",
            Self::ReportsResolve(_) => "reports.resolve",
            Self::ServerSay(_) => "server.say",
            Self::ServerMotd(_) => "server.motd",
            Self::ServerLock(_) => "server.lock",
            Self::ServerShutdown(_) => "server.shutdown",
            Self::ServerState => "server.state",
            Self::ServerBackup => "server.backup",
            Self::AccountRename(_) => "account.rename",
            Self::AccountReclaimNames(_) => "account.reclaim_names",
            Self::AdminRole => "admin.role",
            Self::AccountRecord(_) => "account.record",
            Self::AccountNote(_) => "account.note",
            Self::AccountTradeBlock(_) => "account.trade_block",
            Self::AccountTradeUnblock(_) => "account.trade_unblock",
            Self::AccessDeny(_) => "access.deny",
            Self::AccessUndeny(_) => "access.undeny",
            Self::AccessDenied(_) => "access.denied",
            Self::PlayerCommand(_) => "player.command",
        }
    }

    /// Whether the request changes state and must therefore be audited. A dry-run
    /// `import.apply` does not; the puppet methods other than `puppet.list` and `puppet.status`
    /// do, although puppets live in memory only, since they change what a live world holds.
    pub fn is_mutating(&self) -> bool {
        match self {
            Self::Status
            | Self::ServerMetrics
            | Self::ServerNet
            | Self::AdminRole
            | Self::AccountRecord(_)
            | Self::AccessDenied(_)
            | Self::AccountSanctions(_)
            | Self::ReportsList(_)
            | Self::ServerState
            | Self::TelemetryReport(_)
            | Self::TelemetryExport(_)
            | Self::AccountList
            | Self::AccountPending
            | Self::ImportStatus(_)
            | Self::WorldList
            | Self::WorldAreas(_)
            | Self::WorldZone(_)
            | Self::WorldDungeons(_)
            | Self::PuppetList
            | Self::PuppetStatus(_)
            | Self::InventoryList(_)
            | Self::CollectionList(_)
            | Self::ItemSearch(_)
            | Self::AuditTail(_)
            | Self::MobList
            | Self::PlayerWhere(_)
            | Self::GardenList(_)
            | Self::ClaimsList(_)
            | Self::ProgressionShow(_)
            | Self::MetricsShow(_)
            | Self::BadgesList(_)
            | Self::TitlesList(_)
            | Self::AdventuresShow(_)
            | Self::GoldenThreadShow(_)
            | Self::BoardsShow(_)
            | Self::ChallengeShow
            | Self::PvpShow
            | Self::TradeList
            | Self::MarketList(_)
            | Self::AccountSnapshots(_)
            | Self::AccountExport(_)
            | Self::EconomyFlow(_)
            | Self::TradeHistory(_)
            | Self::ClubList
            | Self::ClubShow(_)
            | Self::ClubDetached
            | Self::AuthStatus
            | Self::AuthSessions(_)
            | Self::InviteList => false,
            Self::ImportApply(params) => !params.dry_run,
            Self::GearRestat(params) => params.apply,
            Self::AccountAllow(_)
            | Self::AccountDeny(_)
            | Self::AccountAllowPending(_)
            | Self::AccountResetProfile(_)
            | Self::ImportArm(_)
            | Self::ImportCancel(_)
            | Self::ImportSkip(_)
            | Self::WorldCreate(_)
            | Self::WorldReset(_)
            | Self::WorldProtect(_)
            | Self::WorldUnprotect(_)
            | Self::WorldPvp(_)
            | Self::WorldProtection(_)
            | Self::WorldAssign(_)
            | Self::WorldTp(_)
            | Self::WorldDungeonPlace(_)
            | Self::WorldPlaceObject(_)
            | Self::WorldRegen(_)
            | Self::PuppetAdd(_)
            | Self::PuppetAct(_)
            | Self::PuppetRemove(_)
            | Self::InventoryGrant(_)
            | Self::InventoryRemove(_)
            | Self::GearGrant(_)
            | Self::GemGrant(_)
            | Self::XpGrant(_)
            | Self::LevelSet(_)
            | Self::SubclassSet(_)
            | Self::ProgressionSet(_)
            | Self::MasteryGrant(_)
            | Self::MasterySet(_)
            | Self::AccountPrivilege(_)
            | Self::AccountCollections(_)
            | Self::WalletGrant(_)
            | Self::StoreGrant(_)
            | Self::ClaimsGrant(_)
            | Self::ClaimsGrantAll(_)
            | Self::ServerReload
            | Self::AccountRestore(_)
            | Self::AccountDelete(_)
            | Self::MetricsSet(_)
            | Self::BadgesGrant(_)
            | Self::TitlesGrant(_)
            | Self::AdventuresGrant(_)
            | Self::AdventuresComplete(_)
            | Self::GoldenThreadSet(_)
            | Self::GoldenThreadReset(_)
            | Self::BoardsClear(_)
            | Self::DailySet(_)
            | Self::TomeSet(_)
            | Self::RestedSet(_)
            | Self::ChallengeStart(_)
            | Self::ChallengeStop
            | Self::PvpOpen(_)
            | Self::CollectionGrant(_)
            | Self::CollectionRemove(_)
            | Self::MobSpawn(_)
            | Self::MobTitan(_)
            | Self::MobDespawn(_)
            | Self::MobKill(_)
            | Self::TowerRun(_)
            | Self::CornerstoneImport(_)
            | Self::GardenAge(_)
            | Self::CraftingSkill(_)
            | Self::MarketCancel(_)
            | Self::ClubDisband(_)
            | Self::ClubRestore(_)
            | Self::ClubPurge(_)
            | Self::AuthTicket(_)
            | Self::AuthRevoke(_)
            | Self::AuthSignup(_)
            | Self::InviteCreate(_)
            | Self::InviteRevoke(_)
            | Self::RedeemCreate(_)
            | Self::AccountSetupCode(_)
            | Self::AccountBan(_)
            | Self::AccountUnban(_)
            | Self::AccountMute(_)
            | Self::AccountUnmute(_)
            | Self::SessionKick(_)
            | Self::ReportsResolve(_)
            | Self::ServerSay(_)
            | Self::ServerMotd(_)
            | Self::ServerLock(_)
            | Self::ServerShutdown(_)
            | Self::ServerBackup
            | Self::AccountRename(_)
            | Self::AccountReclaimNames(_)
            | Self::AccountNote(_)
            | Self::AccountTradeBlock(_)
            | Self::AccountTradeUnblock(_)
            | Self::AccessDeny(_)
            | Self::AccessUndeny(_)
            | Self::PlayerCommand(_) => true,
        }
    }

    /// Checks the rules the parameter types cannot express: the `confirm: true` guards, the
    /// ranges of counts, levels, tiers and amounts (the `*_MAX` constants), short printable
    /// labels, and [`PuppetAction::check`].
    ///
    /// # Errors
    ///
    /// An [`AdminError::INVALID_PARAMS`] error naming the rule.
    pub fn validate(&self) -> Result<(), AdminError> {
        let checked = match self {
            Self::AccountRename(params) if params.name.is_some() == params.next_login => Err(
                InvalidValue::new("account.rename takes a name or next_login, one of the two"),
            ),
            Self::AccountReclaimNames(ReclaimParams {
                days: Some(days), ..
            }) if *days < RECLAIM_DAYS_MIN => Err(InvalidValue::new(format!(
                "days must be at least {RECLAIM_DAYS_MIN}"
            ))),
            Self::AccountBan(BanParams {
                reason, minutes, ..
            })
            | Self::AccountTradeBlock(BanParams {
                reason, minutes, ..
            })
            | Self::AccountMute(MuteParams {
                reason, minutes, ..
            }) => check_sanction(reason, *minutes),
            Self::AccountNote(params) => check_note(&params.text),
            Self::AccessDeny(params) if params.network.is_some() == params.account.is_some() => {
                Err(InvalidValue::new(
                    "access.deny takes a network or an account, one of the two",
                ))
            }
            Self::AccessDeny(params) => params
                .network
                .as_deref()
                .map_or(Ok(()), check_network)
                .and_then(|()| check_sanction(&params.reason, params.minutes)),
            Self::PlayerCommand(params) if !params.line.as_str().starts_with('!') => Err(
                InvalidValue::new("a command line starts with '!' (!help lists them)"),
            ),
            Self::ReportsResolve(params) => check_reason("outcome", &params.outcome),
            Self::ServerShutdown(params)
                if params.cancel && (params.seconds.is_some() || params.restart) =>
            {
                Err(InvalidValue::new(
                    "server.shutdown with cancel takes no seconds or restart",
                ))
            }
            Self::ServerShutdown(ShutdownParams {
                seconds: Some(seconds),
                ..
            }) if *seconds > SHUTDOWN_SECONDS_MAX => Err(InvalidValue::new(format!(
                "seconds must be 0 to {SHUTDOWN_SECONDS_MAX}"
            ))),
            Self::WorldReset(params) if !params.confirm => {
                Err(InvalidValue::new("world.reset requires \"confirm\": true"))
            }
            Self::WorldRegen(params) if !params.confirm => {
                Err(InvalidValue::new("world.regen requires \"confirm\": true"))
            }
            Self::WorldPlaceObject(params) if params.rotation.is_some_and(|r| r > 3) => {
                Err(InvalidValue::new("rotation must be 0 to 3 quarter turns"))
            }
            Self::CornerstoneImport(params) if params.slot.is_some_and(|slot| slot > 3) => {
                Err(InvalidValue::new("slot must be 0 to 3"))
            }
            Self::CornerstoneImport(params) => check_free_text("name", &params.name),
            Self::TowerRun(params)
                if params.kit.is_empty()
                    || params.kit.len() > KIT_NAME_MAX
                    || !params
                        .kit
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                Err(InvalidValue::new(format!(
                    "kit must be 1 to {KIT_NAME_MAX} letters, digits or '_'"
                )))
            }
            Self::WorldDungeonPlace(params)
                if params.kit.len() > KIT_NAME_MAX
                    || !params
                        .kit
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
                    || params
                        .kit
                        .split('/')
                        .any(|part| part.bytes().all(|b| b == b'.')) =>
            {
                Err(InvalidValue::new(format!(
                    "kit must be 1 to {KIT_NAME_MAX} letters, digits, '_', '-', '.' or '/' \
                     between names"
                )))
            }
            Self::InviteCreate(params) if !(1..=INVITE_USES_MAX).contains(&params.uses) => Err(
                InvalidValue::new(format!("uses must be 1 to {INVITE_USES_MAX}")),
            ),
            Self::InviteCreate(InviteCreateParams {
                days: Some(days), ..
            })
            | Self::AccountSetupCode(SetupCodeParams {
                days: Some(days), ..
            }) if !(1..=CODE_DAYS_MAX).contains(days) => Err(InvalidValue::new(format!(
                "days must be 1 to {CODE_DAYS_MAX}"
            ))),
            Self::InviteCreate(InviteCreateParams {
                note: Some(note), ..
            }) if note.chars().count() > INVITE_NOTE_MAX => Err(InvalidValue::new(format!(
                "a note is at most {INVITE_NOTE_MAX} characters"
            ))),
            Self::InviteCreate(InviteCreateParams {
                note: Some(note), ..
            }) => check_free_text("note", note),
            Self::AuthSignup(AuthSignupParams {
                mode: None,
                approval: None,
            }) => Err(InvalidValue::new("auth.signup needs a mode or approval")),
            Self::ImportSkip(params) if !params.confirm => {
                Err(InvalidValue::new("import.skip requires \"confirm\": true"))
            }
            Self::AccountResetProfile(params) if !params.confirm => Err(InvalidValue::new(
                "account.reset_profile requires \"confirm\": true",
            )),
            Self::AccountRestore(params) if !params.confirm => Err(InvalidValue::new(
                "account.restore requires \"confirm\": true",
            )),
            Self::AccountDelete(params) if !params.confirm => Err(InvalidValue::new(
                "account.delete requires \"confirm\": true",
            )),
            Self::EconomyFlow(params) => params.check(),
            Self::TradeHistory(params) => params.check(),
            Self::ClaimsGrantAll(params) => params.check(),
            Self::RedeemCreate(params) => params.check(),
            Self::WorldCreate(params)
                if matches!(
                    params.kind,
                    WorldKind::Run
                        | WorldKind::TowerLobby
                        | WorldKind::Club
                        | WorldKind::SkyRealm
                        | WorldKind::GeodeHub
                        | WorldKind::Tutorial
                        | WorldKind::GeodeCave
                ) =>
            {
                Err(InvalidValue::new(
                    "run, tower_lobby, club, sky_realm, geode_hub, tutorial and geode_cave worlds are trvd's own",
                ))
            }
            Self::WorldCreate(params) => match (&params.name, params.tier) {
                (Some(_), None) => Ok(()),
                (None, Some(tier)) if tier > WORLD_TIER_MAX => Err(InvalidValue::new(format!(
                    "tier must be between 0 and {WORLD_TIER_MAX}"
                ))),
                (None, Some(_)) if params.kind != WorldKind::Adventure => {
                    Err(InvalidValue::new("a world of a tier is an adventure world"))
                }
                (None, Some(_)) => Ok(()),
                (Some(_), Some(_)) => Err(InvalidValue::new(
                    "a world of a tier takes its tier's name: give a name or a tier, not both",
                )),
                (None, None) => Err(InvalidValue::new("a world needs a name or a tier")),
            },
            Self::WorldProtect(WorldProtectParams {
                label: Some(label), ..
            }) => check_free_text("label", label),
            Self::PuppetAct(params) => params.action.check(),
            Self::WorldTp(WorldTpParams {
                position: Some(position),
                ..
            }) => check_position(position),
            Self::InventoryGrant(params) if !(1..=GRANT_MAX).contains(&params.count) => Err(
                InvalidValue::new(format!("count must be between 1 and {GRANT_MAX}")),
            ),
            Self::InventoryRemove(InventoryRemoveParams { count: Some(0), .. }) => {
                Err(InvalidValue::new("count must be at least 1"))
            }
            Self::GearGrant(params) => params.check(),
            Self::GemGrant(params) => params.check(),
            Self::MobSpawn(params) if !(1..=MOB_SPAWN_MAX).contains(&params.count) => Err(
                InvalidValue::new(format!("count must be between 1 and {MOB_SPAWN_MAX}")),
            ),
            Self::GardenAge(params) if !(1..=GARDEN_AGE_MAX).contains(&params.hours) => Err(
                InvalidValue::new(format!("hours must be between 1 and {GARDEN_AGE_MAX}")),
            ),
            Self::CraftingSkill(params) => check_free_text("profession", &params.profession),
            Self::MarketCancel(params)
                if params.listing.len() != LISTING_ID_CHARS
                    || !(params.listing.bytes()).all(|b| b.is_ascii_hexdigit() || b == b'-') =>
            {
                Err(InvalidValue::new(format!(
                    "listing must be a listing's id, {LISTING_ID_CHARS} hex digits and dashes"
                )))
            }
            Self::ClubShow(params) | Self::ClubDisband(params) => {
                check_free_text("club", &params.club)
            }
            Self::ClubRestore(ClubRestoreParams { club: 0, .. })
            | Self::ClubPurge(ClubIdParams { club: 0 }) => {
                Err(InvalidValue::new("club must be a club's id, 1 or more"))
            }
            Self::ChallengeStart(params) => check_free_text("key", &params.key),
            Self::PvpOpen(PvpOpenParams {
                kills: Some(kills), ..
            }) if !(1..=PVP_KILLS_MAX).contains(kills) => Err(InvalidValue::new(format!(
                "kills must be between 1 and {PVP_KILLS_MAX}"
            ))),
            Self::PvpOpen(PvpOpenParams {
                minutes: Some(minutes),
                ..
            }) if !(1..=PVP_MINUTES_MAX).contains(minutes) => Err(InvalidValue::new(format!(
                "minutes must be between 1 and {PVP_MINUTES_MAX}"
            ))),
            Self::PvpOpen(params) => check_free_text("mode", &params.mode).and_then(|()| {
                params
                    .map
                    .as_ref()
                    .map_or(Ok(()), |map| check_free_text("map", map))
            }),
            Self::AdventuresGrant(params) | Self::AdventuresComplete(params) => {
                check_free_text("id", &params.id)
            }
            Self::GoldenThreadSet(params) => check_free_text("step", &params.step),
            Self::ProgressionSet(params) => check_free_text("system", &params.system)
                .and_then(|()| check_free_text("node", &params.node)),
            Self::MobTitan(MobTitanParams { floor: 0, .. }) => {
                Err(InvalidValue::new("floor must be at least 1"))
            }
            Self::XpGrant(params) if !(1..=XP_GRANT_MAX).contains(&params.amount) => Err(
                InvalidValue::new(format!("amount must be between 1 and {XP_GRANT_MAX}")),
            ),
            Self::LevelSet(params) if !(1..=CLASS_LEVEL_MAX).contains(&params.level) => Err(
                InvalidValue::new(format!("level must be between 1 and {CLASS_LEVEL_MAX}")),
            ),
            Self::MasteryGrant(params) if !(1..=MASTERY_GRANT_MAX).contains(&params.amount) => Err(
                InvalidValue::new(format!("amount must be between 1 and {MASTERY_GRANT_MAX}")),
            ),
            Self::TitlesGrant(params) if params.title.is_none() && params.colour.is_none() => {
                Err(InvalidValue::new("give a title, a colour or both"))
            }
            Self::TitlesGrant(params) if params.colour.is_some_and(|c| !(1..=9).contains(&c)) => {
                Err(InvalidValue::new("colour must be between 1 and 9"))
            }
            Self::TitlesGrant(params)
                if params
                    .days
                    .is_some_and(|days| !(1..=NAME_COLOUR_DAYS_MAX).contains(&days)) =>
            {
                Err(InvalidValue::new(format!(
                    "days must be between 1 and {NAME_COLOUR_DAYS_MAX}"
                )))
            }
            Self::MasterySet(params) if params.level > MASTERY_LEVEL_MAX => Err(InvalidValue::new(
                format!("level must be between 0 and {MASTERY_LEVEL_MAX}"),
            )),
            Self::WalletGrant(params)
                if params.amount == 0
                    || params.amount.unsigned_abs() > WALLET_GRANT_MAX.unsigned_abs() =>
            {
                Err(InvalidValue::new(format!(
                    "amount must be between 1 and {WALLET_GRANT_MAX} either way"
                )))
            }
            Self::StoreGrant(params)
                if params.product.is_some() == params.entitlement.is_some() =>
            {
                Err(InvalidValue::new(
                    "name a product or an entitlement, one of them",
                ))
            }
            Self::ClaimsGrant(params) if params.key.is_some() == params.item.is_some() => Err(
                InvalidValue::new("name a template's key or an item, one of them"),
            ),
            Self::ClaimsGrant(params)
                if params.key.is_some() && (params.count.is_some() || params.text.is_some()) =>
            {
                Err(InvalidValue::new(
                    "count and text go with an item, not a key",
                ))
            }
            Self::ClaimsGrant(params)
                if params.count.is_some_and(|n| !(1..=GRANT_MAX).contains(&n)) =>
            {
                Err(InvalidValue::new(format!(
                    "count must be between 1 and {GRANT_MAX}"
                )))
            }
            Self::DailySet(params)
                if params.stars.is_some_and(|n| n > DAILY_STARS_MAX)
                    || params.fills.is_some_and(|n| n > DAILY_FILLS_MAX)
                    || params.login_day.is_some_and(|n| n > LOGIN_DAY_MAX) =>
            {
                Err(InvalidValue::new(format!(
                    "stars go to {DAILY_STARS_MAX}, fills to {DAILY_FILLS_MAX} and the login day \
                     to {LOGIN_DAY_MAX}"
                )))
            }
            Self::MetricsSet(params) if params.value < 0 => {
                Err(InvalidValue::new("a counter is 0 or more"))
            }
            Self::TomeSet(params)
                if [params.charge, params.auto]
                    .iter()
                    .any(|n| n.is_some_and(|n| n > TOME_CHARGE_MAX)) =>
            {
                Err(InvalidValue::new(format!(
                    "a charge goes to {TOME_CHARGE_MAX}"
                )))
            }
            Self::RestedSet(params) if params.minutes.is_some_and(|n| n > RESTED_MINUTES_MAX) => {
                Err(InvalidValue::new(format!(
                    "minutes go to {RESTED_MINUTES_MAX}"
                )))
            }
            Self::CollectionGrant(params) | Self::CollectionRemove(params)
                if params.prefab.is_none() && params.kind.is_none() =>
            {
                Err(InvalidValue::new("name a collectable's prefab or a kind"))
            }
            Self::ItemSearch(params)
                if params
                    .limit
                    .is_some_and(|limit| !(1..=ITEM_SEARCH_MAX).contains(&limit)) =>
            {
                Err(InvalidValue::new(format!(
                    "limit must be between 1 and {ITEM_SEARCH_MAX}"
                )))
            }
            Self::AuditTail(params) if !(1..=AUDIT_TAIL_MAX).contains(&params.n) => Err(
                InvalidValue::new(format!("n must be between 1 and {AUDIT_TAIL_MAX}")),
            ),
            Self::AuditTail(AuditTailParams {
                action_prefix: Some(prefix),
                ..
            }) => check_free_text("action prefix", prefix),
            _ => Ok(()),
        };
        checked.map_err(|invalid| AdminError::invalid_params(invalid.message()))
    }

    /// Builds a request from a method name and its raw `params`.
    ///
    /// For methods without parameters, `params` may be absent, `null` or an empty object.
    ///
    /// # Errors
    ///
    /// [`AdminError::UNKNOWN_METHOD`] for a method not in [`METHODS`], otherwise
    /// [`AdminError::INVALID_PARAMS`] when `params` do not fit the method. Does not run
    /// [`Request::validate`].
    pub fn from_method_params(method: &str, params: Option<Value>) -> Result<Self, AdminError> {
        if !METHODS.contains(&method) {
            return Err(AdminError::unknown_method(format!(
                "unknown method {}",
                quote_for_message(method)
            )));
        }
        let params = match params {
            Some(Value::Null) => None,
            Some(Value::Object(map)) if map.is_empty() && PARAMLESS.contains(&method) => None,
            other => other,
        };
        let mut object = Map::new();
        object.insert("method".to_owned(), Value::String(method.to_owned()));
        if let Some(params) = params {
            object.insert("params".to_owned(), params);
        }
        serde_json::from_value(Value::Object(object)).map_err(|error| {
            AdminError::invalid_params(format!(
                "invalid params for {method}: {}",
                redact_values(&error.to_string())
            ))
        })
    }
}

/// How a value that serde quotes in an error message ends.
#[derive(Clone, Copy)]
enum ValueEnd {
    /// At the next backtick: integers, floats, booleans.
    Backtick,
    /// After exactly one character and a backtick.
    OneChar,
    /// At the closing quote of a `Debug`-escaped string.
    DebugString,
    /// At the backtick before the list of expected variants.
    BeforeExpected,
}

/// Where serde repeats a caller-supplied value, as `(text before it, kind kept, end)`.
const ECHOED_VALUES: [(&str, &str, ValueEnd); 6] = [
    ("boolean `", "boolean", ValueEnd::Backtick),
    ("integer `", "integer", ValueEnd::Backtick),
    ("floating point `", "floating point", ValueEnd::Backtick),
    ("character `", "character", ValueEnd::OneChar),
    ("string \"", "string", ValueEnd::DebugString),
    (
        "unknown variant `",
        "unknown variant",
        ValueEnd::BeforeExpected,
    ),
];

/// Drops the values serde repeats in its messages ("invalid type: integer \`12345678\`, expected
/// a string") and keeps only their kind: the value may be a Glyph account id or an email sent
/// with the wrong JSON type, and error messages travel and get displayed.
fn redact_values(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some((at, (marker, kind, end))) = ECHOED_VALUES
        .iter()
        .filter_map(|echo| rest.find(echo.0).map(|at| (at, *echo)))
        .min_by_key(|(at, _)| *at)
    {
        out.push_str(&rest[..at]);
        out.push_str(kind);
        let value = &rest[at + marker.len()..];
        // When the end cannot be found the remainder is dropped rather than shown.
        rest = match end {
            ValueEnd::Backtick => value.find('`').map_or("", |end| &value[end + 1..]),
            ValueEnd::OneChar => {
                let mut chars = value.chars();
                chars.next();
                chars.as_str().strip_prefix('`').unwrap_or("")
            }
            ValueEnd::DebugString => {
                let mut chars = value.chars();
                loop {
                    match chars.next() {
                        Some('\\') => {
                            chars.next();
                        }
                        Some('"') => break chars.as_str(),
                        Some(_) => {}
                        None => break "",
                    }
                }
            }
            // The variant is not escaped, but the expected list never contains this text.
            ValueEnd::BeforeExpected => value
                .rfind("`, expected ")
                .or_else(|| value.rfind("`, there are no variants"))
                .map_or("", |end| &value[end + 1..]),
        };
    }
    out.push_str(rest);
    out
}

/// Checks a ban's or a mute's reason and minutes.
fn check_sanction(reason: &str, minutes: Option<u32>) -> Result<(), InvalidValue> {
    check_reason("reason", reason)?;
    match minutes {
        Some(minutes) if !(1..=SANCTION_MINUTES_MAX).contains(&minutes) => Err(InvalidValue::new(
            format!("minutes must be 1 to {SANCTION_MINUTES_MAX}"),
        )),
        _ => Ok(()),
    }
}

/// Checks a note: 1 to [`NOTE_TEXT_MAX`] characters, no control characters.
fn check_note(text: &str) -> Result<(), InvalidValue> {
    if text.trim().is_empty()
        || text.chars().count() > NOTE_TEXT_MAX
        || text.chars().any(char::is_control)
    {
        return Err(InvalidValue::new(format!(
            "a note must be 1 to {NOTE_TEXT_MAX} characters, without control characters"
        )));
    }
    Ok(())
}

/// Checks a reason or an outcome: 1 to [`SANCTION_REASON_MAX`] characters, no control
/// characters.
fn check_reason(what: &str, text: &str) -> Result<(), InvalidValue> {
    if text.trim().is_empty() {
        return Err(InvalidValue::new(format!("{what} is empty")));
    }
    if text.chars().count() > SANCTION_REASON_MAX {
        return Err(InvalidValue::new(format!(
            "{what} is longer than {SANCTION_REASON_MAX} characters"
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(InvalidValue::new(format!(
            "{what} contains control characters"
        )));
    }
    Ok(())
}

/// Quotes caller-supplied text for an error message, cut to a short prefix.
pub(crate) fn quote_for_message(text: &str) -> String {
    const MAX: usize = 40;
    let mut quoted = String::from("\"");
    for c in text.chars().take(MAX) {
        quoted.extend(c.escape_debug());
    }
    if text.chars().nth(MAX).is_some() {
        quoted.push_str("...");
    }
    quoted.push('"');
    quoted
}

/// Checks a point of `world.tp` or `puppet.act`: three finite coordinates within
/// [`PUPPET_COORDINATE_MAX`] of 0.
fn check_position(position: &[f32; 3]) -> Result<(), InvalidValue> {
    for (axis, value) in ["x", "y", "z"].into_iter().zip(position) {
        if !(value.is_finite() && value.abs() <= PUPPET_COORDINATE_MAX) {
            return Err(InvalidValue::new(format!(
                "{axis} must be a finite coordinate between -{PUPPET_COORDINATE_MAX} and \
                 {PUPPET_COORDINATE_MAX}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;
    use crate::grants::StatName;
    use crate::types::{AccountId, WorldId};
    use crate::wire::{decode_request, encode_request};

    fn account(id: u64) -> AccountParams {
        AccountParams {
            account: AccountRef::Id(AccountId(id)),
        }
    }

    fn world_name(name: &str) -> WorldName {
        WorldName::new(name).unwrap()
    }

    /// Every variant with the exact JSON it must produce.
    fn samples() -> Vec<(Request, Value)> {
        vec![
            (Request::Status, json!({"method": "status"})),
            (Request::ServerMetrics, json!({"method": "server.metrics"})),
            (Request::ServerNet, json!({"method": "server.net"})),
            (
                Request::TelemetryReport(TelemetryReportParams {
                    section: TelemetrySection::Calls,
                    window: TelemetryWindow::Week,
                    all: false,
                    unanswered: true,
                }),
                json!({"method": "telemetry.report",
                       "params": {"section": "calls", "window": "7d", "all": false,
                                  "unanswered": true}}),
            ),
            (
                Request::TelemetryExport(TelemetryExportParams {
                    window: TelemetryWindow::Month,
                }),
                json!({"method": "telemetry.export", "params": {"window": "30d"}}),
            ),
            (Request::AccountList, json!({"method": "account.list"})),
            (
                Request::AccountAllow(AccountAllowParams {
                    glyph_account_id: GlyphAccountId::new("12345678").unwrap(),
                    display_name: Some(DisplayName::new("Rick").unwrap()),
                }),
                json!({"method": "account.allow",
                       "params": {"glyph_account_id": "12345678", "display_name": "Rick"}}),
            ),
            (
                Request::AccountDeny(account(3)),
                json!({"method": "account.deny", "params": {"account": 3}}),
            ),
            (
                Request::AccountPending,
                json!({"method": "account.pending"}),
            ),
            (
                Request::AccountAllowPending(AllowPendingParams {
                    token: PendingToken::new("p-1a2b").unwrap(),
                    display_name: None,
                }),
                json!({"method": "account.allow_pending", "params": {"token": "p-1a2b"}}),
            ),
            (
                Request::AccountResetProfile(AccountResetProfileParams {
                    account: AccountRef::Id(AccountId(3)),
                    confirm: true,
                }),
                json!({"method": "account.reset_profile",
                       "params": {"account": 3, "confirm": true}}),
            ),
            (
                Request::ImportStatus(account(3)),
                json!({"method": "import.status", "params": {"account": 3}}),
            ),
            (
                Request::ImportArm(account(3)),
                json!({"method": "import.arm", "params": {"account": 3}}),
            ),
            (
                Request::ImportCancel(account(3)),
                json!({"method": "import.cancel", "params": {"account": 3}}),
            ),
            (
                Request::ImportApply(ImportApplyParams {
                    account: AccountRef::Id(AccountId(3)),
                    mode: MergeMode::RemoteWins,
                    include_cornerstone: true,
                    dry_run: false,
                }),
                json!({"method": "import.apply",
                       "params": {"account": 3, "mode": "remote_wins",
                                  "include_cornerstone": true, "dry_run": false}}),
            ),
            (
                Request::ImportSkip(ImportSkipParams {
                    account: AccountRef::Id(AccountId(4)),
                    confirm: true,
                }),
                json!({"method": "import.skip", "params": {"account": 4, "confirm": true}}),
            ),
            (Request::WorldList, json!({"method": "world.list"})),
            (
                Request::WorldCreate(WorldCreateParams {
                    name: Some(world_name("hub")),
                    kind: WorldKind::Hub,
                    seed: Some(42),
                    tier: None,
                }),
                json!({"method": "world.create",
                       "params": {"name": "hub", "kind": "hub", "seed": 42}}),
            ),
            (
                Request::WorldAssign(WorldAssignParams {
                    account: AccountRef::Id(AccountId(4)),
                    world: Some(WorldRef::Id(WorldId(2))),
                }),
                json!({"method": "world.assign", "params": {"account": 4, "world": 2}}),
            ),
            (
                Request::WorldTp(WorldTpParams {
                    account: AccountRef::Id(AccountId(4)),
                    world: WorldRef::Id(WorldId(2)),
                    position: Some([1.5, 90.0, -3.5]),
                }),
                json!({"method": "world.tp",
                       "params": {"account": 4, "world": 2, "position": [1.5, 90.0, -3.5]}}),
            ),
            (
                Request::WorldZone(WorldZoneParams {
                    world: WorldRef::Id(WorldId(2)),
                    x: -300,
                    z: 45,
                }),
                json!({"method": "world.zone", "params": {"world": 2, "x": -300, "z": 45}}),
            ),
            (
                Request::WorldDungeons(WorldParams {
                    world: WorldRef::Id(WorldId(2)),
                }),
                json!({"method": "world.dungeons", "params": {"world": 2}}),
            ),
            (
                Request::AccountPrivilege(AccountPrivilegeParams {
                    account: AccountRef::Id(AccountId(3)),
                    level: PrivilegeName::Staff,
                }),
                json!({"method": "account.privilege", "params": {"account": 3, "level": "staff"}}),
            ),
            (
                Request::AccountCollections(AccountCollectionsParams {
                    account: AccountRef::Id(AccountId(3)),
                    mode: CollectionsMode::All,
                }),
                json!({"method": "account.collections", "params": {"account": 3, "mode": "all"}}),
            ),
            (
                Request::WalletGrant(WalletGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    currency: CurrencyName::Credits,
                    amount: -500,
                }),
                json!({"method": "wallet.grant",
                    "params": {"account": 3, "currency": "credits", "amount": -500}}),
            ),
            (
                Request::StoreGrant(StoreGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    product: Some("TROVE_BARD_PACK".into()),
                    entitlement: None,
                }),
                json!({"method": "store.grant",
                    "params": {"account": 3, "product": "TROVE_BARD_PACK"}}),
            ),
            (
                Request::WorldPlaceObject(WorldPlaceObjectParams {
                    world: WorldRef::Id(WorldId(1)),
                    prefab: PrefabPath::new("placeable/chest_community").unwrap(),
                    at: [10, 40, -3],
                    rotation: Some(2),
                }),
                json!({"method": "world.place_object", "params": {"world": 1,
                    "prefab": "placeable/chest_community", "at": [10, 40, -3], "rotation": 2}}),
            ),
            (
                Request::WorldDungeonPlace(WorldDungeonPlaceParams {
                    world: WorldRef::Id(WorldId(2)),
                    kit: "lair".into(),
                    at: Some([100, -40]),
                }),
                json!({"method": "world.dungeon_place",
                       "params": {"world": 2, "kit": "lair", "at": [100, -40]}}),
            ),
            (
                Request::WorldRegen(WorldRegenParams {
                    world: WorldRef::Id(WorldId(2)),
                    seed: Some(7),
                    confirm: true,
                }),
                json!({"method": "world.regen", "params": {"world": 2, "seed": 7, "confirm": true}}),
            ),
            (
                Request::WorldReset(WorldResetParams {
                    world: WorldRef::Id(WorldId(2)),
                    confirm: true,
                }),
                json!({"method": "world.reset", "params": {"world": 2, "confirm": true}}),
            ),
            (
                Request::WorldPvp(WorldPvpParams {
                    world: WorldRef::Id(WorldId(1)),
                    enabled: true,
                }),
                json!({"method": "world.pvp", "params": {"world": 1, "enabled": true}}),
            ),
            (
                Request::WorldProtection(WorldProtectionParams {
                    world: WorldRef::Name(world_name("hub")),
                    enabled: false,
                }),
                json!({"method": "world.protection", "params": {"world": "hub", "enabled": false}}),
            ),
            (
                Request::WorldProtect(WorldProtectParams {
                    world: WorldRef::Name(world_name("hub")),
                    aabb: Aabb::new([-8, 0, -8], [8, 64, 8]).unwrap(),
                    label: Some("centre".to_owned()),
                }),
                json!({"method": "world.protect",
                       "params": {"world": "hub",
                                  "aabb": {"min": [-8, 0, -8], "max": [8, 64, 8]},
                                  "label": "centre"}}),
            ),
            (
                Request::WorldUnprotect(WorldUnprotectParams {
                    world: WorldRef::Name(world_name("hub")),
                    area_id: AreaId(5),
                }),
                json!({"method": "world.unprotect", "params": {"world": "hub", "area_id": 5}}),
            ),
            (
                Request::WorldAreas(WorldParams {
                    world: WorldRef::Id(WorldId(1)),
                }),
                json!({"method": "world.areas", "params": {"world": 1}}),
            ),
            (
                Request::PuppetAdd(PuppetAddParams {
                    account: AccountRef::Id(AccountId(3)),
                    world: Some(WorldRef::Name(world_name("hub"))),
                    name: Some(DisplayName::new("Dummy").unwrap()),
                    visible: true,
                }),
                json!({"method": "puppet.add",
                       "params": {"account": 3, "world": "hub", "name": "Dummy",
                                  "visible": true}}),
            ),
            (Request::PuppetList, json!({"method": "puppet.list"})),
            (
                Request::PuppetStatus(PuppetParams { puppet: 1 }),
                json!({"method": "puppet.status", "params": {"puppet": 1}}),
            ),
            (
                Request::PuppetAct(PuppetActParams {
                    puppet: 1,
                    action: PuppetAction::Goto {
                        x: 10.5,
                        y: 0.0,
                        z: -3.25,
                    },
                }),
                json!({"method": "puppet.act",
                       "params": {"puppet": 1,
                                  "action": {"kind": "goto", "x": 10.5, "y": 0.0, "z": -3.25}}}),
            ),
            (
                Request::PuppetRemove(PuppetParams { puppet: 2 }),
                json!({"method": "puppet.remove", "params": {"puppet": 2}}),
            ),
            (
                Request::InventoryGrant(InventoryGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: PrefabPath::new("placeable/block/primal/yellow").unwrap(),
                    count: 40,
                }),
                json!({"method": "inventory.grant", "params": {"account": 3,
                       "prefab": "placeable/block/primal/yellow", "count": 40}}),
            ),
            (
                Request::InventoryRemove(InventoryRemoveParams {
                    account: AccountRef::Id(AccountId(3)),
                    container: ContainerName::Chest2,
                    slot: 7,
                    count: Some(2),
                }),
                json!({"method": "inventory.remove", "params": {"account": 3,
                       "container": "chest2", "slot": 7, "count": 2}}),
            ),
            (
                Request::InventoryList(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "inventory.list", "params": {"account": 3}}),
            ),
            (
                Request::GearGrant(GearGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: Some(PrefabPath::new("equipment/zq_sword").unwrap()),
                    item_type: None,
                    rarity: Some(7),
                    level: Some(2),
                    stats: vec![StatGiven {
                        stat: StatName::CriticalDamage,
                        amount: Some(12.5),
                    }],
                    style: Some(StyleName::new("zq_sword_b.blueprint").unwrap()),
                    unchecked: false,
                }),
                json!({"method": "gear.grant", "params": {"account": 3,
                       "prefab": "equipment/zq_sword", "rarity": 7, "level": 2,
                       "stats": [{"stat": "critical_damage", "amount": 12.5}],
                       "style": "zq_sword_b.blueprint"}}),
            ),
            (
                Request::ItemSearch(ItemSearchParams {
                    query: ItemQuery::new("zq party hat").unwrap(),
                    kind: ItemSearchKind::Gear,
                    limit: Some(20),
                }),
                json!({"method": "item.search", "params": {"query": "zq party hat",
                       "kind": "gear", "limit": 20}}),
            ),
            (
                Request::GemGrant(GemGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: Some(PrefabPath::new("item/gem/zq_gem").unwrap()),
                    element: None,
                    size: None,
                    ability: None,
                    tier: Some(3),
                    level: Some(1),
                    stats: Vec::new(),
                    unchecked: false,
                }),
                json!({"method": "gem.grant", "params": {"account": 3,
                       "prefab": "item/gem/zq_gem", "tier": 3, "level": 1}}),
            ),
            (
                Request::XpGrant(XpGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    amount: 500,
                    class: None,
                }),
                json!({"method": "xp.grant", "params": {"account": 3, "amount": 500}}),
            ),
            (
                Request::LevelSet(LevelSetParams {
                    account: AccountRef::Id(AccountId(3)),
                    level: 20,
                    class: Some(ClassName::new("knight").unwrap()),
                }),
                json!({"method": "level.set", "params": {"account": 3, "level": 20,
                       "class": "knight"}}),
            ),
            (
                Request::SubclassSet(SubclassSetParams {
                    account: AccountRef::Id(AccountId(3)),
                    class: ClassName::new("knight").unwrap(),
                    subclass: Some(ClassName::new("solarion").unwrap()),
                }),
                json!({"method": "subclass.set", "params": {"account": 3, "class": "knight",
                       "subclass": "solarion"}}),
            ),
            (
                Request::ProgressionShow(account(3)),
                json!({"method": "progression.show", "params": {"account": 3}}),
            ),
            (
                Request::ProgressionSet(ProgressionSetParams {
                    account: AccountRef::Id(AccountId(3)),
                    system: "standard".into(),
                    node: "gl.pve.b.0".into(),
                    action: ProgressionAction::Unlock,
                }),
                json!({"method": "progression.set", "params": {"account": 3, "system": "standard",
                       "node": "gl.pve.b.0", "action": "unlock"}}),
            ),
            (
                Request::MasteryGrant(MasteryGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    amount: 250,
                    track: MasteryTrackName::Trv,
                }),
                json!({"method": "mastery.grant", "params": {"account": 3, "amount": 250}}),
            ),
            (
                Request::MasterySet(MasterySetParams {
                    account: AccountRef::Id(AccountId(3)),
                    level: 0,
                    track: MasteryTrackName::Geode,
                }),
                json!({"method": "mastery.set",
                       "params": {"account": 3, "level": 0, "track": "geode"}}),
            ),
            (
                Request::CollectionGrant(CollectionParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: Some(CollectableKey::new("collections/mount/dragon_zq").unwrap()),
                    kind: None,
                }),
                json!({"method": "collection.grant", "params": {"account": 3,
                       "prefab": "collections/mount/dragon_zq"}}),
            ),
            (
                Request::CollectionRemove(CollectionParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: None,
                    kind: Some(CollectionKindName::FishingPole),
                }),
                json!({"method": "collection.remove", "params": {"account": 3,
                       "kind": "fishing_pole"}}),
            ),
            (
                Request::CollectionList(CollectionListParams {
                    account: AccountRef::Id(AccountId(3)),
                    kind: None,
                }),
                json!({"method": "collection.list", "params": {"account": 3}}),
            ),
            (
                Request::AuditTail(AuditTailParams {
                    n: 20,
                    action_prefix: Some("import.".to_owned()),
                }),
                json!({"method": "audit.tail", "params": {"n": 20, "action_prefix": "import."}}),
            ),
            (Request::MobList, json!({"method": "mob.list"})),
            (
                Request::MobSpawn(MobSpawnParams {
                    account: AccountRef::Id(AccountId(3)),
                    mob: MobName::new("spider").unwrap(),
                    count: 2,
                    role: Some(MobRole::DungeonBoss),
                }),
                json!({"method": "mob.spawn",
                       "params": {"account": 3, "mob": "spider", "count": 2, "role": "dungeon_boss"}}),
            ),
            (
                Request::MobTitan(MobTitanParams {
                    account: AccountRef::Id(AccountId(3)),
                    floor: 1,
                    difficulty: TowerDifficulty::Hard,
                }),
                json!({"method": "mob.titan",
                       "params": {"account": 3, "floor": 1, "difficulty": "hard"}}),
            ),
            (
                Request::MobDespawn(account(3)),
                json!({"method": "mob.despawn", "params": {"account": 3}}),
            ),
            (
                Request::MobKill(MobKillParams {
                    account: AccountRef::Id(AccountId(3)),
                    reach: Some(40.0),
                    bosses: true,
                }),
                json!({"method": "mob.kill", "params": {"account": 3, "reach": 40.0, "bosses": true}}),
            ),
            (
                Request::TowerRun(TowerRunParams {
                    account: AccountRef::Id(AccountId(3)),
                    kit: "shadowdungeon_titan".to_owned(),
                    floor: 2,
                    difficulty: TowerDifficulty::Hard,
                    seed: 7,
                }),
                json!({"method": "tower.run", "params": {"account": 3, "kit": "shadowdungeon_titan", "floor": 2, "difficulty": "hard", "seed": 7}}),
            ),
            (
                Request::PlayerWhere(account(3)),
                json!({"method": "player.where", "params": {"account": 3}}),
            ),
            (
                Request::CornerstoneImport(CornerstoneImportParams {
                    account: AccountRef::Id(AccountId(3)),
                    name: "zq.cornerstone.jsonl".to_owned(),
                    text: "{}\n".to_owned(),
                    slot: Some(2),
                }),
                json!({"method": "cornerstone.import",
                       "params": {"account": 3, "name": "zq.cornerstone.jsonl", "text": "{}\n",
                                  "slot": 2}}),
            ),
            (
                Request::GardenList(account(3)),
                json!({"method": "garden.list", "params": {"account": 3}}),
            ),
            (
                Request::ClaimsList(account(3)),
                json!({"method": "claims.list", "params": {"account": 3}}),
            ),
            (
                Request::MetricsShow(account(3)),
                json!({"method": "metrics.show", "params": {"account": 3}}),
            ),
            (
                Request::BadgesList(account(3)),
                json!({"method": "badges.list", "params": {"account": 3}}),
            ),
            (
                Request::BadgesGrant(BadgesGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    group: "boxesopened_badge".into(),
                    rank: 0,
                }),
                json!({"method": "badges.grant", "params":
                    {"account": 3, "group": "boxesopened_badge", "rank": 0}}),
            ),
            (
                Request::TitlesList(account(3)),
                json!({"method": "titles.list", "params": {"account": 3}}),
            ),
            (
                Request::TitlesGrant(TitlesGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    title: Some("metric_enemykills_1".into()),
                    colour: Some(9),
                    days: Some(7),
                    remove: false,
                }),
                json!({"method": "titles.grant", "params":
                    {"account": 3, "title": "metric_enemykills_1", "colour": 9, "days": 7}}),
            ),
            (
                Request::AdventuresShow(account(3)),
                json!({"method": "adventures.show", "params": {"account": 3}}),
            ),
            (
                Request::AdventuresGrant(AdventureParams {
                    account: AccountRef::Id(AccountId(3)),
                    id: "adv_geode_gabbro_interact_critter".into(),
                }),
                json!({"method": "adventures.grant", "params":
                    {"account": 3, "id": "adv_geode_gabbro_interact_critter"}}),
            ),
            (
                Request::AdventuresComplete(AdventureParams {
                    account: AccountRef::Id(AccountId(3)),
                    id: "adv_geode_gabbro_interact_critter".into(),
                }),
                json!({"method": "adventures.complete", "params":
                    {"account": 3, "id": "adv_geode_gabbro_interact_critter"}}),
            ),
            (
                Request::GoldenThreadShow(account(3)),
                json!({"method": "goldenthread.show", "params": {"account": 3}}),
            ),
            (
                Request::GoldenThreadSet(GoldenThreadParams {
                    account: AccountRef::Id(AccountId(3)),
                    step: "09".into(),
                }),
                json!({"method": "goldenthread.set", "params": {"account": 3, "step": "09"}}),
            ),
            (
                Request::GoldenThreadReset(account(3)),
                json!({"method": "goldenthread.reset", "params": {"account": 3}}),
            ),
            (
                Request::BoardsShow(BoardsShowParams {
                    board: -1,
                    last: true,
                }),
                json!({"method": "boards.show", "params": {"board": -1, "last": true}}),
            ),
            (
                Request::BoardsClear(BoardsClearParams {
                    board: 21003,
                    account: Some(AccountRef::Id(AccountId(3))),
                }),
                json!({"method": "boards.clear", "params": {"board": 21003, "account": 3}}),
            ),
            (
                Request::MetricsSet(MetricsSetParams {
                    account: AccountRef::Id(AccountId(3)),
                    metric: "BoxesOpened".into(),
                    value: 49,
                }),
                json!({"method": "metrics.set", "params":
                    {"account": 3, "metric": "BoxesOpened", "value": 49}}),
            ),
            (
                Request::ClaimsGrant(ClaimsGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    key: Some("tome_flux".into()),
                    item: None,
                    count: None,
                    text: None,
                }),
                json!({"method": "claims.grant", "params": {"account": 3, "key": "tome_flux"}}),
            ),
            (
                Request::DailySet(DailySetParams {
                    account: AccountRef::Id(AccountId(3)),
                    stars: Some(45),
                    fills: None,
                    new_day: false,
                    login_day: None,
                }),
                json!({"method": "daily.set", "params": {"account": 3, "stars": 45}}),
            ),
            (
                Request::TomeSet(TomeSetParams {
                    account: AccountRef::Id(AccountId(3)),
                    charge: Some(19_500),
                    auto: None,
                    clear: false,
                }),
                json!({"method": "tome.set", "params": {"account": 3, "charge": 19_500}}),
            ),
            (
                Request::RestedSet(RestedSetParams {
                    account: AccountRef::Id(AccountId(3)),
                    minutes: Some(30),
                }),
                json!({"method": "rested.set", "params": {"account": 3, "minutes": 30}}),
            ),
            (Request::ChallengeShow, json!({"method": "challenge.show"})),
            (
                Request::ChallengeStart(ChallengeStartParams {
                    key: "candy_quest".into(),
                    minutes: Some(5),
                }),
                json!({"method": "challenge.start",
                       "params": {"key": "candy_quest", "minutes": 5}}),
            ),
            (Request::ChallengeStop, json!({"method": "challenge.stop"})),
            (
                Request::PvpOpen(PvpOpenParams {
                    mode: "teamdm_3v3".into(),
                    map: None,
                    kills: Some(5),
                    minutes: None,
                }),
                json!({"method": "pvp.open", "params": {"mode": "teamdm_3v3", "kills": 5}}),
            ),
            (Request::PvpShow, json!({"method": "pvp.show"})),
            (
                Request::GardenAge(GardenAgeParams {
                    account: AccountRef::Id(AccountId(3)),
                    hours: 4,
                }),
                json!({"method": "garden.age", "params": {"account": 3, "hours": 4}}),
            ),
            (
                Request::CraftingSkill(CraftingSkillParams {
                    account: AccountRef::Id(AccountId(3)),
                    profession: "gardening".into(),
                    skill: 150,
                }),
                json!({"method": "crafting.skill",
                       "params": {"account": 3, "profession": "gardening", "skill": 150}}),
            ),
            (Request::TradeList, json!({"method": "trade.list"})),
            (
                Request::MarketList(MarketListParams {
                    account: Some(AccountRef::Id(AccountId(3))),
                    state: Some(ListingStateName::Expired),
                }),
                json!({"method": "market.list", "params": {"account": 3, "state": "expired"}}),
            ),
            (
                Request::MarketCancel(MarketCancelParams {
                    listing: "0f8fad5b-d9cb-469f-a165-70867728950e".into(),
                }),
                json!({"method": "market.cancel",
                       "params": {"listing": "0f8fad5b-d9cb-469f-a165-70867728950e"}}),
            ),
            (Request::ServerReload, json!({"method": "server.reload"})),
            (
                Request::AccountSnapshots(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "account.snapshots", "params": {"account": 3}}),
            ),
            (
                Request::AccountRestore(crate::operations::RestoreParams {
                    account: AccountRef::Id(AccountId(3)),
                    snapshot: 7,
                    confirm: true,
                }),
                json!({"method": "account.restore",
                       "params": {"account": 3, "snapshot": 7, "confirm": true}}),
            ),
            (
                Request::AccountExport(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "account.export", "params": {"account": 3}}),
            ),
            (
                Request::AccountDelete(crate::operations::DeleteParams {
                    account: AccountRef::Id(AccountId(3)),
                    confirm: true,
                }),
                json!({"method": "account.delete", "params": {"account": 3, "confirm": true}}),
            ),
            (
                Request::EconomyFlow(crate::operations::FlowParams {
                    account: AccountRef::Id(AccountId(3)),
                    item: Some(PrefabPath::new("item/crafting/flux").unwrap()),
                    limit: Some(20),
                }),
                json!({"method": "economy.flow",
                       "params": {"account": 3, "item": "item/crafting/flux", "limit": 20}}),
            ),
            (
                Request::TradeHistory(crate::operations::TradeHistoryParams {
                    account: None,
                    limit: None,
                }),
                json!({"method": "trade.history", "params": {}}),
            ),
            (
                Request::ClaimsGrantAll(crate::operations::GrantAllParams {
                    items: vec![crate::operations::Stack {
                        item: PrefabPath::new("item/crafting/flux").unwrap(),
                        count: 500,
                    }],
                    text: Some("ApologyForTheBugs".into()),
                    days: Some(7),
                }),
                json!({"method": "claims.grant_all",
                       "params": {"items": [{"item": "item/crafting/flux", "count": 500}],
                                  "text": "ApologyForTheBugs", "days": 7}}),
            ),
            (Request::ClubList, json!({"method": "club.list"})),
            (
                Request::ClubShow(ClubParams { club: "7".into() }),
                json!({"method": "club.show", "params": {"club": "7"}}),
            ),
            (
                Request::ClubDisband(ClubParams {
                    club: "Zq Crew".into(),
                }),
                json!({"method": "club.disband", "params": {"club": "Zq Crew"}}),
            ),
            (Request::ClubDetached, json!({"method": "club.detached"})),
            (
                Request::GearRestat(GearRestatParams { apply: true }),
                json!({"method": "gear.restat", "params": {"apply": true}}),
            ),
            (
                Request::ClubRestore(ClubRestoreParams {
                    club: 7,
                    master: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "club.restore", "params": {"club": 7, "master": 3}}),
            ),
            (
                Request::ClubPurge(ClubIdParams { club: 7 }),
                json!({"method": "club.purge", "params": {"club": 7}}),
            ),
            (
                Request::AuthTicket(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "auth.ticket", "params": {"account": 3}}),
            ),
            (
                Request::AuthRevoke(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "auth.revoke", "params": {"account": 3}}),
            ),
            (Request::AuthStatus, json!({"method": "auth.status"})),
            (
                Request::AuthSignup(AuthSignupParams {
                    mode: Some(SignupMode::Open),
                    approval: Some(true),
                }),
                json!({"method": "auth.signup", "params": {"mode": "open", "approval": true}}),
            ),
            (
                Request::AuthSessions(AuthSessionsParams { account: None }),
                json!({"method": "auth.sessions", "params": {}}),
            ),
            (
                Request::InviteCreate(InviteCreateParams {
                    uses: 5,
                    days: Some(7),
                    note: None,
                    inviter: Some(AccountRef::Id(AccountId(3))),
                }),
                json!({"method": "invite.create", "params": {"uses": 5, "days": 7, "inviter": 3}}),
            ),
            (
                Request::RedeemCreate(crate::operations::RedeemCreateParams {
                    template: None,
                    items: vec![crate::operations::Stack {
                        item: PrefabPath::new("item/crafting/flux").unwrap(),
                        count: 500,
                    }],
                    text: None,
                    uses: 100,
                    days: Some(14),
                    code: Some("WINTER2026".into()),
                    note: None,
                }),
                json!({"method": "redeem.create", "params": {"items": [{"item": "item/crafting/flux",
                       "count": 500}], "uses": 100, "days": 14, "code": "WINTER2026"}}),
            ),
            (Request::InviteList, json!({"method": "invite.list"})),
            (
                Request::InviteRevoke(InviteRevokeParams { id: 2 }),
                json!({"method": "invite.revoke", "params": {"id": 2}}),
            ),
            (
                Request::AccountSetupCode(SetupCodeParams {
                    account: AccountRef::Id(AccountId(3)),
                    days: None,
                }),
                json!({"method": "account.setup_code", "params": {"account": 3}}),
            ),
            (
                Request::AccountBan(BanParams {
                    account: AccountRef::Id(AccountId(3)),
                    reason: "spam".to_owned(),
                    minutes: Some(60),
                }),
                json!({"method": "account.ban",
                       "params": {"account": 3, "reason": "spam", "minutes": 60}}),
            ),
            (
                Request::AccountUnban(account(3)),
                json!({"method": "account.unban", "params": {"account": 3}}),
            ),
            (
                Request::AccountMute(MuteParams {
                    account: AccountRef::Id(AccountId(3)),
                    reason: "spam".to_owned(),
                    minutes: None,
                    channel: Some(MuteChannelName::Global),
                }),
                json!({"method": "account.mute",
                       "params": {"account": 3, "reason": "spam", "channel": "global"}}),
            ),
            (
                Request::AccountUnmute(account(3)),
                json!({"method": "account.unmute", "params": {"account": 3}}),
            ),
            (
                Request::AccountSanctions(account(3)),
                json!({"method": "account.sanctions", "params": {"account": 3}}),
            ),
            (
                Request::SessionKick(KickParams {
                    account: AccountRef::Id(AccountId(3)),
                    to: KickTo::Hub,
                    line: None,
                }),
                json!({"method": "session.kick", "params": {"account": 3, "to": "hub"}}),
            ),
            (
                Request::ReportsList(ReportsListParams { all: true }),
                json!({"method": "reports.list", "params": {"all": true}}),
            ),
            (
                Request::ReportsResolve(ReportResolveParams {
                    id: 4,
                    outcome: "muted".to_owned(),
                }),
                json!({"method": "reports.resolve", "params": {"id": 4, "outcome": "muted"}}),
            ),
            (
                Request::ServerSay(ServerSayParams {
                    text: ChatText::new("Back soon").unwrap(),
                    world: None,
                }),
                json!({"method": "server.say", "params": {"text": "Back soon"}}),
            ),
            (
                Request::ServerMotd(MotdParams { text: None }),
                json!({"method": "server.motd", "params": {}}),
            ),
            (
                Request::ServerLock(LockParams { on: true }),
                json!({"method": "server.lock", "params": {"on": true}}),
            ),
            (
                Request::ServerShutdown(ShutdownParams {
                    seconds: Some(600),
                    restart: true,
                    cancel: false,
                }),
                json!({"method": "server.shutdown",
                       "params": {"seconds": 600, "restart": true, "cancel": false}}),
            ),
            (Request::ServerState, json!({"method": "server.state"})),
            (Request::ServerBackup, json!({"method": "server.backup"})),
            (
                Request::AccountRename(RenameParams {
                    account: AccountRef::Id(AccountId(3)),
                    name: Some("Zqnew".to_owned()),
                    next_login: false,
                }),
                json!({"method": "account.rename", "params": {"account": 3, "name": "Zqnew", "next_login": false}}),
            ),
            (
                Request::AccountReclaimNames(ReclaimParams {
                    days: Some(365),
                    apply: true,
                }),
                json!({"method": "account.reclaim_names", "params": {"days": 365, "apply": true}}),
            ),
            (Request::AdminRole, json!({"method": "admin.role"})),
            (
                Request::AccountRecord(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "account.record", "params": {"account": 3}}),
            ),
            (
                Request::AccountNote(NoteParams {
                    account: AccountRef::Id(AccountId(3)),
                    text: "warned twice".to_owned(),
                }),
                json!({"method": "account.note", "params": {"account": 3, "text": "warned twice"}}),
            ),
            (
                Request::AccountTradeBlock(BanParams {
                    account: AccountRef::Id(AccountId(3)),
                    reason: "scam".to_owned(),
                    minutes: None,
                }),
                json!({"method": "account.trade_block", "params": {"account": 3, "reason": "scam"}}),
            ),
            (
                Request::AccountTradeUnblock(AccountParams {
                    account: AccountRef::Id(AccountId(3)),
                }),
                json!({"method": "account.trade_unblock", "params": {"account": 3}}),
            ),
            (
                Request::AccessDeny(DenyParams {
                    network: Some("192.0.2.0/24".to_owned()),
                    account: None,
                    reason: "abuse".to_owned(),
                    minutes: Some(60),
                }),
                json!({"method": "access.deny",
                       "params": {"network": "192.0.2.0/24", "reason": "abuse", "minutes": 60}}),
            ),
            (
                Request::AccessUndeny(UndenyParams { id: 4 }),
                json!({"method": "access.undeny", "params": {"id": 4}}),
            ),
            (
                Request::AccessDenied(DeniedListParams { all: true }),
                json!({"method": "access.denied", "params": {"all": true}}),
            ),
            (
                Request::PlayerCommand(PlayerCommandParams {
                    account: AccountRef::Id(AccountId(3)),
                    line: ChatText::new("!pickup").unwrap(),
                }),
                json!({"method": "player.command", "params": {"account": 3, "line": "!pickup"}}),
            ),
        ]
    }

    #[test]
    fn every_variant_round_trips_with_its_exact_method_string() {
        let samples = samples();
        let mut seen = BTreeSet::new();
        for (request, expected) in &samples {
            let method = expected["method"].as_str().unwrap();
            assert_eq!(request.method(), method);
            assert_eq!(
                &serde_json::to_value(request).unwrap(),
                expected,
                "{method}"
            );
            assert_eq!(
                &serde_json::from_value::<Request>(expected.clone()).unwrap(),
                request,
                "{method}"
            );

            let line = encode_request(41, request).unwrap();
            assert!(line.ends_with(b"\n"));
            let mut on_wire: Value = serde_json::from_slice(&line).unwrap();
            assert_eq!(on_wire["id"], json!(41));
            on_wire.as_object_mut().unwrap().remove("id");
            assert_eq!(&on_wire, expected, "{method}");
            assert_eq!(decode_request(&line).unwrap(), (41, request.clone()));

            assert_eq!(
                expected.get("params").is_none(),
                PARAMLESS.contains(&method),
                "{method}: params presence"
            );
            assert!(seen.insert(method), "{method} sampled twice");
        }
        assert_eq!(
            seen,
            METHODS.into_iter().collect::<BTreeSet<_>>(),
            "samples must cover METHODS"
        );
        assert_eq!(samples.len(), METHODS.len());
    }

    #[test]
    fn a_world_of_a_tier_and_an_assignment_to_the_hub_leave_out_what_they_lack() {
        let cases = [
            (
                Request::WorldCreate(WorldCreateParams {
                    name: None,
                    kind: WorldKind::Adventure,
                    seed: None,
                    tier: Some(3),
                }),
                json!({"method": "world.create", "params": {"kind": "adventure", "tier": 3}}),
            ),
            (
                Request::WorldAssign(WorldAssignParams {
                    account: AccountRef::Id(AccountId(4)),
                    world: None,
                }),
                json!({"method": "world.assign", "params": {"account": 4}}),
            ),
        ];
        for (request, expected) in cases {
            assert_eq!(serde_json::to_value(&request).unwrap(), expected);
            assert_eq!(
                serde_json::from_value::<Request>(expected).unwrap(),
                request
            );
        }
    }

    #[test]
    fn grants_without_a_prefab_round_trip() {
        let cases = [
            (
                Request::GearGrant(GearGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: None,
                    item_type: Some(GearType::Hat),
                    rarity: None,
                    level: None,
                    stats: Vec::new(),
                    style: None,
                    unchecked: false,
                }),
                json!({"method": "gear.grant", "params": {"account": 3, "item_type": "hat"}}),
            ),
            (
                Request::GemGrant(GemGrantParams {
                    account: AccountRef::Id(AccountId(3)),
                    prefab: None,
                    element: Some(GemElement::Water),
                    size: Some(GemSize::Big),
                    ability: Some(GemAbility::new("nova_stun").unwrap()),
                    tier: None,
                    level: None,
                    stats: vec![StatGiven {
                        stat: StatName::Light,
                        amount: None,
                    }],
                    unchecked: false,
                }),
                json!({"method": "gem.grant", "params": {"account": 3, "element": "water",
                       "size": "big", "ability": "nova_stun", "stats": [{"stat": "light"}]}}),
            ),
        ];
        for (request, expected) in cases {
            assert_eq!(serde_json::to_value(&request).unwrap(), expected);
            assert_eq!(
                serde_json::from_value::<Request>(expected).unwrap(),
                request
            );
        }
    }

    #[test]
    fn a_gem_grant_without_a_tier_leaves_it_out() {
        let request = Request::GemGrant(GemGrantParams {
            account: AccountRef::Id(AccountId(3)),
            prefab: Some(PrefabPath::new("item/gem/zq_gem").unwrap()),
            element: None,
            size: None,
            ability: None,
            tier: None,
            level: Some(2),
            stats: Vec::new(),
            unchecked: false,
        });
        let expected = json!({"method": "gem.grant", "params": {"account": 3,
                              "prefab": "item/gem/zq_gem", "level": 2}});
        assert_eq!(serde_json::to_value(&request).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<Request>(expected).unwrap(),
            request
        );
    }

    #[test]
    fn mutating_methods_are_flagged() {
        let mutating: BTreeSet<&str> = samples()
            .iter()
            .filter(|(request, _)| request.is_mutating())
            .map(|(request, _)| request.method())
            .collect();
        let expected: BTreeSet<&str> = [
            "account.allow",
            "account.deny",
            "account.allow_pending",
            "account.reset_profile",
            "import.arm",
            "import.cancel",
            "import.apply",
            "import.skip",
            "world.create",
            "world.reset",
            "world.protect",
            "world.unprotect",
            "world.pvp",
            "world.protection",
            "world.assign",
            "world.tp",
            "world.dungeon_place",
            "world.regen",
            "puppet.add",
            "puppet.act",
            "puppet.remove",
            "inventory.grant",
            "inventory.remove",
            "gear.grant",
            "gear.restat",
            "gem.grant",
            "xp.grant",
            "level.set",
            "subclass.set",
            "progression.set",
            "mastery.grant",
            "mastery.set",
            "collection.grant",
            "collection.remove",
            "world.place_object",
            "account.privilege",
            "account.collections",
            "wallet.grant",
            "store.grant",
            "claims.grant",
            "claims.grant_all",
            "server.reload",
            "account.restore",
            "account.delete",
            "metrics.set",
            "badges.grant",
            "titles.grant",
            "adventures.grant",
            "adventures.complete",
            "goldenthread.set",
            "goldenthread.reset",
            "boards.clear",
            "daily.set",
            "tome.set",
            "rested.set",
            "challenge.start",
            "challenge.stop",
            "pvp.open",
            "mob.spawn",
            "mob.titan",
            "mob.despawn",
            "mob.kill",
            "tower.run",
            "cornerstone.import",
            "garden.age",
            "crafting.skill",
            "market.cancel",
            "club.disband",
            "club.restore",
            "club.purge",
            "auth.ticket",
            "auth.revoke",
            "auth.signup",
            "invite.create",
            "invite.revoke",
            "redeem.create",
            "account.setup_code",
            "account.ban",
            "account.unban",
            "account.mute",
            "account.unmute",
            "session.kick",
            "reports.resolve",
            "server.say",
            "server.motd",
            "server.lock",
            "server.shutdown",
            "server.backup",
            "account.rename",
            "account.reclaim_names",
            "account.note",
            "account.trade_block",
            "account.trade_unblock",
            "access.deny",
            "access.undeny",
            "player.command",
        ]
        .into_iter()
        .collect();
        assert_eq!(mutating, expected);

        let dry_run = Request::ImportApply(ImportApplyParams {
            account: AccountRef::Id(AccountId(1)),
            mode: MergeMode::Merge,
            include_cornerstone: false,
            dry_run: true,
        });
        assert!(!dry_run.is_mutating());
    }

    #[test]
    fn paramless_methods_accept_absent_null_or_empty_params() {
        for params in [None, Some(Value::Null), Some(json!({}))] {
            assert_eq!(
                Request::from_method_params("world.list", params).unwrap(),
                Request::WorldList
            );
        }
        let err =
            Request::from_method_params("status", Some(json!({"verbose": true}))).unwrap_err();
        assert_eq!(err.code, AdminError::INVALID_PARAMS);
    }

    #[test]
    fn methods_with_params_reject_missing_or_unknown_fields() {
        for params in [
            None,
            Some(Value::Null),
            Some(json!({})),
            Some(json!({"account": 3, "dry_run": true})),
            Some(json!({"account": "me@example.com"})),
        ] {
            let err = Request::from_method_params("account.deny", params.clone()).unwrap_err();
            assert_eq!(err.code, AdminError::INVALID_PARAMS, "{params:?}");
        }
        let err = Request::from_method_params(
            "import.apply",
            Some(json!({"account": 1, "mode": "merge", "include_cornerstone": false, "dryrun": true})),
        )
        .unwrap_err();
        assert_eq!(err.code, AdminError::INVALID_PARAMS);
    }

    #[test]
    fn unknown_methods_are_reported_with_a_short_quote() {
        let err = Request::from_method_params("world.nuke", None).unwrap_err();
        assert_eq!(err.code, AdminError::UNKNOWN_METHOD);
        assert!(err.message.contains("\"world.nuke\""));

        let long = "x".repeat(500);
        let err = Request::from_method_params(&long, None).unwrap_err();
        assert!(err.message.len() < 100, "{}", err.message);
    }

    #[test]
    fn validation_rules() {
        // A ban needs a reason and keeps to its minutes; a called-off shutdown takes no time.
        let ban = |reason: &str, minutes| {
            Request::AccountBan(BanParams {
                account: AccountRef::Id(AccountId(1)),
                reason: reason.to_owned(),
                minutes,
            })
            .validate()
        };
        assert!(ban("spam", None).is_ok());
        assert!(ban("spam", Some(SANCTION_MINUTES_MAX)).is_ok());
        let deny = |network: Option<&str>, account: Option<u64>| {
            Request::AccessDeny(DenyParams {
                network: network.map(str::to_owned),
                account: account.map(|id| AccountRef::Id(AccountId(id))),
                reason: "abuse".to_owned(),
                minutes: None,
            })
            .validate()
        };
        assert!(deny(Some("192.0.2.7"), None).is_ok());
        assert!(deny(Some("2001:db8::/32"), None).is_ok());
        assert!(deny(None, Some(3)).is_ok());
        assert!(deny(Some("192.0.2.0/33"), None).is_err());
        assert!(deny(Some("example.com"), None).is_err());
        assert!(deny(Some("192.0.2.7"), Some(3)).is_err());
        assert!(deny(None, None).is_err());
        let command = |line: &str| {
            Request::PlayerCommand(PlayerCommandParams {
                account: AccountRef::Id(AccountId(3)),
                line: ChatText::new(line).unwrap(),
            })
            .validate()
        };
        assert!(command("!pickup").is_ok() && command("pickup").is_err());
        assert!(ban(" ", None).is_err());
        assert!(ban("spam", Some(0)).is_err());
        assert!(ban(&"x".repeat(SANCTION_REASON_MAX + 1), None).is_err());
        let shutdown = |seconds, cancel| {
            Request::ServerShutdown(ShutdownParams {
                seconds,
                restart: false,
                cancel,
            })
            .validate()
        };
        assert!(shutdown(None, true).is_ok());
        assert!(shutdown(Some(60), true).is_err());
        assert!(shutdown(Some(SHUTDOWN_SECONDS_MAX + 1), false).is_err());
        // Experience and levels keep to their ranges.
        let xp = |amount| {
            Request::XpGrant(XpGrantParams {
                account: AccountRef::Id(AccountId(1)),
                amount,
                class: None,
            })
            .validate()
        };
        let level = |level| {
            Request::LevelSet(LevelSetParams {
                account: AccountRef::Id(AccountId(1)),
                level,
                class: None,
            })
            .validate()
        };
        // A regeneration needs its confirmation; a kit's name keeps to its characters.
        let regen = |confirm| {
            Request::WorldRegen(WorldRegenParams {
                world: WorldRef::Id(WorldId(1)),
                seed: None,
                confirm,
            })
            .validate()
        };
        assert!(regen(true).is_ok() && regen(false).is_err());
        // A listing is named by its whole id.
        let cancel = |listing: &str| {
            let listing = listing.to_owned();
            Request::MarketCancel(MarketCancelParams { listing }).validate()
        };
        assert!(cancel("0f8fad5b-d9cb-469f-a165-70867728950e").is_ok());
        assert!(cancel("0f8fad5b").is_err() && cancel(&"z".repeat(36)).is_err());
        let place = |kit: &str| {
            Request::WorldDungeonPlace(WorldDungeonPlaceParams {
                world: WorldRef::Id(WorldId(1)),
                kit: kit.into(),
                at: None,
            })
            .validate()
        };
        assert!(place("faesanctuary").is_ok() && place("lair").is_ok());
        assert!(place("lair/candy/cookie").is_ok() && place("lair//cookie").is_err());
        assert!(place("").is_err() && place("../x").is_err() && place(&"k".repeat(65)).is_err());
        // A cornerstone import names a slot of 0 to 3 and its file by printable text.
        let import = |name: &str, slot| {
            Request::CornerstoneImport(CornerstoneImportParams {
                account: AccountRef::Id(AccountId(1)),
                name: name.into(),
                text: String::new(),
                slot,
            })
            .validate()
        };
        assert!(import("hut.jsonl", Some(3)).is_ok() && import("hut.jsonl", None).is_ok());
        assert!(import("hut.jsonl", Some(4)).is_err() && import("", None).is_err());
        assert!(import("hut\n.jsonl", None).is_err());
        assert!(xp(1).is_ok() && xp(XP_GRANT_MAX).is_ok());
        assert!(level(1).is_ok() && level(CLASS_LEVEL_MAX).is_ok());
        for refused in [
            xp(0),
            xp(XP_GRANT_MAX + 1),
            level(0),
            level(CLASS_LEVEL_MAX + 1),
        ] {
            assert_eq!(refused.unwrap_err().code, AdminError::INVALID_PARAMS);
        }
        let mastery = |amount| {
            Request::MasteryGrant(MasteryGrantParams {
                account: AccountRef::Id(AccountId(1)),
                amount,
                track: MasteryTrackName::Trv,
            })
            .validate()
        };
        let mastery_level = |level| {
            Request::MasterySet(MasterySetParams {
                account: AccountRef::Id(AccountId(1)),
                level,
                track: MasteryTrackName::Trv,
            })
            .validate()
        };
        assert!(mastery(MASTERY_GRANT_MAX).is_ok() && mastery_level(0).is_ok());
        assert!(mastery_level(MASTERY_LEVEL_MAX).is_ok());
        for refused in [mastery(0), mastery_level(MASTERY_LEVEL_MAX + 1)] {
            assert_eq!(refused.unwrap_err().code, AdminError::INVALID_PARAMS);
        }
        // A wallet change moves a balance by 1 up to a balance's top, either way.
        let wallet = |amount| {
            Request::WalletGrant(WalletGrantParams {
                account: AccountRef::Id(AccountId(1)),
                currency: CurrencyName::Credits,
                amount,
            })
            .validate()
        };
        assert!(wallet(-WALLET_GRANT_MAX).is_ok() && wallet(WALLET_GRANT_MAX).is_ok());
        for amount in [0, WALLET_GRANT_MAX + 1, i64::MIN] {
            assert_eq!(wallet(amount).unwrap_err().code, AdminError::INVALID_PARAMS);
        }
        // A collection change names a prefab or a kind.
        let collection = |prefab: Option<&str>, kind| {
            Request::CollectionRemove(CollectionParams {
                account: AccountRef::Id(AccountId(1)),
                prefab: prefab.map(|p| CollectableKey::new(p).unwrap()),
                kind,
            })
            .validate()
        };
        assert!(collection(Some("collections/mount/zq"), None).is_ok());
        assert!(collection(None, Some(CollectionKindName::Mount)).is_ok());
        assert_eq!(
            collection(None, None).unwrap_err().code,
            AdminError::INVALID_PARAMS
        );
        // A store grant names a product or a named list.
        let store = |product: Option<&str>, entitlement: Option<&str>| {
            Request::StoreGrant(StoreGrantParams {
                account: AccountRef::Id(AccountId(1)),
                product: product.map(str::to_owned),
                entitlement: entitlement.map(str::to_owned),
            })
            .validate()
        };
        assert!(store(Some("ZQ"), None).is_ok() && store(None, Some("ZQ")).is_ok());
        for refused in [store(None, None), store(Some("ZQ"), Some("ZQ"))] {
            assert_eq!(refused.unwrap_err().code, AdminError::INVALID_PARAMS);
        }
        // A claim's count and text go with its item, not with a key.
        let claim = |key: Option<&str>, count| {
            Request::ClaimsGrant(ClaimsGrantParams {
                account: AccountRef::Id(AccountId(1)),
                key: key.map(str::to_owned),
                item: key.is_none().then(|| PrefabPath::new("item/zq").unwrap()),
                count,
                text: None,
            })
            .validate()
        };
        assert!(claim(Some("zq"), None).is_ok() && claim(None, Some(2)).is_ok());
        let refused = claim(Some("zq"), Some(2)).unwrap_err();
        assert_eq!(refused.code, AdminError::INVALID_PARAMS);
        // A world takes a name, or else the tier of an adventure world, at most 15.
        let create = |name: Option<&str>, kind, tier| {
            Request::WorldCreate(WorldCreateParams {
                name: name.map(world_name),
                kind,
                seed: None,
                tier,
            })
            .validate()
        };
        assert!(create(Some("forest"), WorldKind::Adventure, None).is_ok());
        assert!(create(None, WorldKind::Adventure, Some(WORLD_TIER_MAX)).is_ok());
        for refused in [
            create(None, WorldKind::Adventure, Some(WORLD_TIER_MAX + 1)),
            create(None, WorldKind::Hub, Some(0)),
            create(Some("forest"), WorldKind::Adventure, Some(0)),
            create(None, WorldKind::Adventure, None),
            create(Some("forest"), WorldKind::Run, None),
        ] {
            assert_eq!(refused.unwrap_err().code, AdminError::INVALID_PARAMS);
        }
        let reset = Request::WorldReset(WorldResetParams {
            world: WorldRef::Id(WorldId(1)),
            confirm: false,
        });
        assert_eq!(
            reset.validate().unwrap_err().code,
            AdminError::INVALID_PARAMS
        );
        let skip = |confirm| {
            Request::ImportSkip(ImportSkipParams {
                account: AccountRef::Id(AccountId(1)),
                confirm,
            })
        };
        let refused = skip(false).validate().unwrap_err();
        assert_eq!(refused.code, AdminError::INVALID_PARAMS);
        assert!(refused.message.contains("confirm"), "{refused}");
        assert!(skip(true).validate().is_ok());
        let reset_profile = |confirm| {
            Request::AccountResetProfile(AccountResetProfileParams {
                account: AccountRef::Id(AccountId(1)),
                confirm,
            })
        };
        let refused = reset_profile(false).validate().unwrap_err();
        assert_eq!(refused.code, AdminError::INVALID_PARAMS);
        assert!(refused.message.contains("confirm"), "{refused}");
        assert!(reset_profile(true).validate().is_ok());
        assert_eq!(
            Request::from_method_params("account.reset_profile", Some(json!({"account": 1})))
                .unwrap_err()
                .code,
            AdminError::INVALID_PARAMS,
            "confirm is required on the wire"
        );
        assert_eq!(
            Request::from_method_params("import.skip", Some(json!({"account": 1})))
                .unwrap_err()
                .code,
            AdminError::INVALID_PARAMS,
            "confirm is required on the wire"
        );

        let account = || AccountRef::Id(AccountId(3));
        let prefab = || PrefabPath::new("item/zq_potion").unwrap();
        for (count, ok) in [
            (0, false),
            (1, true),
            (GRANT_MAX, true),
            (GRANT_MAX + 1, false),
        ] {
            let grant = Request::InventoryGrant(InventoryGrantParams {
                account: account(),
                prefab: prefab(),
                count,
            });
            assert_eq!(grant.validate().is_ok(), ok, "count {count}");
        }
        let remove = |count| {
            Request::InventoryRemove(InventoryRemoveParams {
                account: account(),
                container: ContainerName::Bag,
                slot: 0,
                count,
            })
        };
        assert!(remove(None).validate().is_ok() && remove(Some(1)).validate().is_ok());
        assert!(remove(Some(0)).validate().is_err());
        let gear = |rarity, level, stats: Vec<StatGiven>| GearGrantParams {
            account: account(),
            prefab: Some(prefab()),
            item_type: None,
            rarity,
            level,
            stats,
            style: None,
            unchecked: false,
        };
        let stat = |stat, amount| StatGiven { stat, amount };
        let ok = |params: GearGrantParams| Request::GearGrant(params).validate().is_ok();
        assert!(ok(gear(Some(RARITY_MAX), Some(GEAR_LEVEL_MAX), Vec::new())));
        assert!(ok(gear(None, None, vec![stat(StatName::Jump, Some(1.0))])));
        assert!(!ok(gear(Some(RARITY_MAX + 1), None, Vec::new())));
        assert!(!ok(gear(None, Some(GEAR_LEVEL_MAX + 1), Vec::new())));
        assert!(!ok(gear(None, None, vec![stat(StatName::Jump, Some(0.0))])));
        assert!(!ok(gear(
            None,
            None,
            vec![stat(StatName::Jump, None), stat(StatName::Jump, Some(1.0))]
        )));
        assert!(!ok(gear(None, None, vec![stat(StatName::Jump, None); 6])));
        let both = GearGrantParams {
            item_type: Some(GearType::Hat),
            ..gear(None, None, Vec::new())
        };
        assert!(!ok(both));
        let gem = |tier, level| GemGrantParams {
            account: account(),
            prefab: Some(prefab()),
            element: None,
            size: None,
            ability: None,
            tier,
            level,
            stats: Vec::new(),
            unchecked: false,
        };
        let ok = |params: GemGrantParams| Request::GemGrant(params).validate().is_ok();
        assert!(ok(gem(Some(GEM_TIER_MAX), Some(GEM_LEVEL_MAX))));
        assert!(ok(gem(None, Some(1))) && ok(gem(None, None)));
        assert!(!ok(gem(Some(GEM_TIER_MAX + 1), Some(1))));
        assert!(!ok(gem(None, Some(0))));
        assert!(!ok(gem(None, Some(GEM_LEVEL_MAX + 1))));
        let element = GemGrantParams {
            element: Some(GemElement::Fire),
            ..gem(None, None)
        };
        assert!(!ok(element));
        let small_ability = GemGrantParams {
            prefab: None,
            size: Some(GemSize::Small),
            ability: Some(GemAbility::new("nova_stun").unwrap()),
            ..gem(None, None)
        };
        assert!(!ok(small_ability));

        for n in [0, AUDIT_TAIL_MAX + 1] {
            let tail = Request::AuditTail(AuditTailParams {
                n,
                action_prefix: None,
            });
            assert!(tail.validate().is_err(), "n = {n}");
        }
        let tail = Request::AuditTail(AuditTailParams {
            n: AUDIT_TAIL_MAX,
            action_prefix: Some("world.".to_owned()),
        });
        assert!(tail.validate().is_ok());
        let tail = Request::AuditTail(AuditTailParams {
            n: 5,
            action_prefix: Some(String::new()),
        });
        assert!(tail.validate().is_err());

        let protect = |label: &str| {
            Request::WorldProtect(WorldProtectParams {
                world: WorldRef::Id(WorldId(1)),
                aabb: Aabb::new([0, 0, 0], [1, 1, 1]).unwrap(),
                label: Some(label.to_owned()),
            })
        };
        assert!(protect("centre").validate().is_ok());
        assert!(protect("bad\u{1b}[0m").validate().is_err());
        assert!(protect(&"l".repeat(65)).validate().is_err());
    }

    fn act(action: PuppetAction) -> Request {
        Request::PuppetAct(PuppetActParams { puppet: 1, action })
    }

    /// Every action with the exact JSON it must produce.
    fn actions() -> Vec<(PuppetAction, Value)> {
        vec![
            (
                PuppetAction::Goto {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                },
                json!({"kind": "goto", "x": 1.0, "y": 2.0, "z": 3.0}),
            ),
            (
                PuppetAction::Teleport {
                    x: -1.5,
                    y: 64.0,
                    z: 0.0,
                },
                json!({"kind": "teleport", "x": -1.5, "y": 64.0, "z": 0.0}),
            ),
            (
                PuppetAction::Face { yaw_degrees: 90.0 },
                json!({"kind": "face", "yaw_degrees": 90.0}),
            ),
            (PuppetAction::Stop, json!({"kind": "stop"})),
            (
                PuppetAction::Attack { seconds: 3.0 },
                json!({"kind": "attack", "seconds": 3.0}),
            ),
            (
                PuppetAction::Ability {
                    path: Some(PrefabPath::new("abilities/icemage/icicledrop").unwrap()),
                    aim: Some([1.5, 64.0, -2.0]),
                },
                json!({"kind": "ability", "path": "abilities/icemage/icicledrop",
                       "aim": [1.5, 64.0, -2.0]}),
            ),
            (PuppetAction::Shoot, json!({"kind": "shoot"})),
            (PuppetAction::Fight, json!({"kind": "fight"})),
            (
                PuppetAction::Follow {
                    entity: EntityRef::Id(70_001),
                },
                json!({"kind": "follow", "entity": 70_001}),
            ),
            (
                PuppetAction::Spawn {
                    mob: MobName::new("tortoise_small").unwrap(),
                    count: 2,
                },
                json!({"kind": "spawn", "mob": "tortoise_small", "count": 2}),
            ),
            (PuppetAction::Despawn, json!({"kind": "despawn"})),
            (
                PuppetAction::Titan {
                    floor: 1,
                    difficulty: TowerDifficulty::Ultra,
                },
                json!({"kind": "titan", "floor": 1, "difficulty": "ultra"}),
            ),
            (
                PuppetAction::Say {
                    text: ChatText::new("hello there").unwrap(),
                    channel: ChatChannel::World,
                },
                json!({"kind": "say", "text": "hello there", "channel": "world"}),
            ),
            (PuppetAction::Jump, json!({"kind": "jump"})),
            (
                PuppetAction::Emote {
                    emote: Emote::Dance,
                },
                json!({"kind": "emote", "emote": "dance"}),
            ),
            (
                PuppetAction::Class {
                    class: ClassName::new("knight").unwrap(),
                },
                json!({"kind": "class", "class": "knight"}),
            ),
            (
                PuppetAction::Wander { radius: 6.0 },
                json!({"kind": "wander", "radius": 6.0}),
            ),
            (
                PuppetAction::Equip {
                    prefab: PrefabPath::new("equipment/zq_hat").unwrap(),
                },
                json!({"kind": "equip", "prefab": "equipment/zq_hat"}),
            ),
            (
                PuppetAction::World {
                    world: WorldRef::Id(WorldId(2)),
                },
                json!({"kind": "world", "world": 2}),
            ),
            (
                PuppetAction::Style {
                    style: StyleName::new("zq_hat_style.blueprint").unwrap(),
                },
                json!({"kind": "style", "style": "zq_hat_style.blueprint"}),
            ),
            (
                PuppetAction::Unstyle {
                    style: StyleName::new("zq_hat_style.blueprint").unwrap(),
                },
                json!({"kind": "unstyle", "style": "zq_hat_style.blueprint"}),
            ),
            (
                PuppetAction::Costume {
                    costume: StyleName::new("zq_pirate").unwrap(),
                },
                json!({"kind": "costume", "costume": "zq_pirate"}),
            ),
            (
                PuppetAction::Uncostume {
                    costume: StyleName::new("zq_pirate").unwrap(),
                },
                json!({"kind": "uncostume", "costume": "zq_pirate"}),
            ),
            (
                PuppetAction::Choose {
                    collection: CollectionKindName::Ally,
                    prefab: PrefabPath::new("collections/pet/zq").unwrap(),
                },
                json!({"kind": "choose", "collection": "ally", "prefab": "collections/pet/zq"}),
            ),
            (
                PuppetAction::Unchoose {
                    collection: CollectionKindName::Ally,
                    prefab: PrefabPath::new("collections/pet/zq").unwrap(),
                },
                json!({"kind": "unchoose", "collection": "ally", "prefab": "collections/pet/zq"}),
            ),
        ]
    }

    #[test]
    fn every_puppet_action_round_trips_and_displays_its_bare_name() {
        let actions = actions();
        let mut names = BTreeSet::new();
        for (action, expected) in &actions {
            let kind = expected["kind"].as_str().unwrap();
            assert_eq!(action.name(), kind);
            assert_eq!(action.to_string(), kind);
            assert_eq!(&serde_json::to_value(action).unwrap(), expected, "{kind}");
            assert_eq!(
                &serde_json::from_value::<PuppetAction>(expected.clone()).unwrap(),
                action,
                "{kind}"
            );
            let request = act(action.clone());
            assert!(request.validate().is_ok(), "{kind}");
            let line = encode_request(7, &request).unwrap();
            assert_eq!(decode_request(&line).unwrap(), (7, request));
            assert!(names.insert(kind), "{kind} sampled twice");
        }
        assert_eq!(names.len(), 25, "every action is sampled");

        // An ability without a path or an aim is the bar's class ability.
        let bare = PuppetAction::Ability {
            path: None,
            aim: None,
        };
        assert_eq!(
            serde_json::to_value(&bare).unwrap(),
            json!({"kind": "ability"})
        );
        assert_eq!(
            serde_json::from_value::<PuppetAction>(json!({"kind": "ability"})).unwrap(),
            bare
        );

        // A player to follow by name.
        assert_eq!(
            serde_json::from_value::<PuppetAction>(json!({"kind": "follow", "entity": "Rick"}))
                .unwrap(),
            PuppetAction::Follow {
                entity: EntityRef::Name(DisplayName::new("Rick").unwrap())
            }
        );

        // A line goes on the say channel unless told otherwise, and its Debug keeps the text out.
        let said =
            serde_json::from_value::<PuppetAction>(json!({"kind": "say", "text": " hi "})).unwrap();
        assert_eq!(
            said,
            PuppetAction::Say {
                text: ChatText::new("hi").unwrap(),
                channel: ChatChannel::Say,
            }
        );
        let text = format!("{said:?}");
        assert!(!text.contains("hi\""), "{text}");
        assert!(text.contains("2 chars"), "{text}");

        // Whole numbers are coordinates too.
        assert_eq!(
            serde_json::from_value::<PuppetAction>(
                json!({"kind": "goto", "x": 1, "y": 2, "z": -3})
            )
            .unwrap(),
            PuppetAction::Goto {
                x: 1.0,
                y: 2.0,
                z: -3.0
            }
        );
    }

    #[test]
    fn puppet_params_reject_unknown_or_missing_members() {
        for (method, params) in [
            ("puppet.add", json!({})),
            ("puppet.add", json!({"account": 3, "visble": true})),
            (
                "puppet.add",
                json!({"account": 3, "name": "me@example.com"}),
            ),
            ("puppet.add", json!({"account": 3, "world": "9lives"})),
            ("puppet.status", json!({})),
            ("puppet.status", json!({"puppet": -1})),
            ("puppet.status", json!({"puppet": 1, "verbose": true})),
            ("puppet.remove", json!({"puppet": "1"})),
            ("puppet.act", json!({"puppet": 1})),
            ("puppet.act", json!({"puppet": 1, "action": "stop"})),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "dance"}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"x": 1, "y": 2, "z": 3}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "goto", "x": 1, "y": 2}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "goto", "x": 1, "y": 2, "z": 3, "w": 4}}),
            ),
            // Unknown members of an action without arguments are refused as well.
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "stop", "seconds": 3}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "despawn", "all": true}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "spawn", "mob": "Trex", "count": 1}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "spawn", "mob": "trex", "count": 1.5}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "follow", "entity": -2}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "say", "text": "   "}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "say", "text": "a\u{1b}b"}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "say", "text": "x".repeat(201)}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "say", "text": "hi", "channel": "global"}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "emote", "emote": "moonwalk"}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "class", "class": "Knight"}}),
            ),
            (
                "puppet.act",
                json!({"puppet": 1, "action": {"kind": "jump", "height": 3}}),
            ),
            ("puppet.list", json!({"all": true})),
        ] {
            let error = Request::from_method_params(method, Some(params.clone())).unwrap_err();
            assert_eq!(error.code, AdminError::INVALID_PARAMS, "{method} {params}");
        }

        // visible defaults to false; world and name may be left out.
        assert_eq!(
            Request::from_method_params("puppet.add", Some(json!({"account": "#3"}))).unwrap(),
            Request::PuppetAdd(PuppetAddParams {
                account: AccountRef::Id(AccountId(3)),
                world: None,
                name: None,
                visible: false,
            })
        );
        assert_eq!(
            Request::from_method_params("puppet.list", Some(json!({}))).unwrap(),
            Request::PuppetList
        );
    }

    #[test]
    fn an_objects_rotation_is_a_quarter_turn_count() {
        let request = |rotation| {
            Request::from_method_params(
                "world.place_object",
                Some(json!({"world": 1, "prefab": "placeable/chest_community",
                    "at": [0, 1, 2], "rotation": rotation})),
            )
        };
        assert!(request(3).unwrap().validate().is_ok());
        assert!(request(4).unwrap().validate().is_err());
    }

    #[test]
    fn puppet_actions_keep_to_their_ranges() {
        let goto = |x, y, z| act(PuppetAction::Goto { x, y, z });
        let teleport = |x, y, z| act(PuppetAction::Teleport { x, y, z });
        for ok in [
            goto(0.0, 0.0, 0.0),
            goto(PUPPET_COORDINATE_MAX, -PUPPET_COORDINATE_MAX, 12.5),
            teleport(-PUPPET_COORDINATE_MAX, 64.0, PUPPET_COORDINATE_MAX),
            act(PuppetAction::Face {
                yaw_degrees: -720.0,
            }),
            act(PuppetAction::Attack {
                seconds: PUPPET_ATTACK_MIN_SECONDS,
            }),
            act(PuppetAction::Attack {
                seconds: PUPPET_ATTACK_MAX_SECONDS,
            }),
            act(PuppetAction::Spawn {
                mob: MobName::new("trex").unwrap(),
                count: 1,
            }),
            act(PuppetAction::Spawn {
                mob: MobName::new("trex").unwrap(),
                count: PUPPET_SPAWN_MAX,
            }),
        ] {
            assert!(ok.validate().is_ok(), "{ok:?}");
        }

        for (bad, rule) in [
            (
                act(PuppetAction::Ability {
                    path: None,
                    aim: Some([0.0; 3]),
                }),
                "an aim goes with",
            ),
            (act(PuppetAction::Wander { radius: 0.0 }), "radius"),
            (act(PuppetAction::Wander { radius: 32.5 }), "radius"),
            (act(PuppetAction::Wander { radius: f32::NAN }), "radius"),
            (goto(f32::NAN, 0.0, 0.0), "x must be"),
            (goto(0.0, f32::INFINITY, 0.0), "y must be"),
            (goto(0.0, 0.0, 1.0e6 + 1.0), "z must be"),
            (teleport(-2.0e6, 0.0, 0.0), "x must be"),
            (teleport(0.0, 0.0, f32::NEG_INFINITY), "z must be"),
            (
                act(PuppetAction::Face {
                    yaw_degrees: f32::NAN,
                }),
                "finite angle",
            ),
            (act(PuppetAction::Attack { seconds: 0.05 }), "seconds"),
            (act(PuppetAction::Attack { seconds: 60.5 }), "seconds"),
            (act(PuppetAction::Attack { seconds: f32::NAN }), "seconds"),
            (
                act(PuppetAction::Spawn {
                    mob: MobName::new("trex").unwrap(),
                    count: 0,
                }),
                "count",
            ),
            (
                act(PuppetAction::Spawn {
                    mob: MobName::new("trex").unwrap(),
                    count: PUPPET_SPAWN_MAX + 1,
                }),
                "count",
            ),
        ] {
            let error = bad.validate().unwrap_err();
            assert_eq!(error.code, AdminError::INVALID_PARAMS, "{bad:?}");
            assert!(error.message.contains(rule), "{bad:?}: {error}");
        }

        // On the wire too: a value too large for f32 arrives as infinity and is refused.
        let line = br#"{"id": 1, "method": "puppet.act", "params": {"puppet": 1,
            "action": {"kind": "teleport", "x": 1e300, "y": 0, "z": 0}}}"#;
        let rejected = decode_request(line).unwrap_err();
        assert_eq!(rejected.id, Some(1));
        assert_eq!(rejected.error.code, AdminError::INVALID_PARAMS);
        let line = br#"{"id": 2, "method": "puppet.act", "params": {"puppet": 1,
            "action": {"kind": "spawn", "mob": "trex", "count": 6}}}"#;
        assert_eq!(
            decode_request(line).unwrap_err().error.code,
            AdminError::INVALID_PARAMS
        );
    }

    #[test]
    fn redaction_keeps_the_kind_and_drops_the_value() {
        for (message, expected) in [
            (
                "invalid type: integer `12345678`, expected a string",
                "invalid type: integer, expected a string",
            ),
            (
                "invalid value: integer `-5`, expected u64",
                "invalid value: integer, expected u64",
            ),
            (
                "invalid type: floating point `1.5`, expected u32",
                "invalid type: floating point, expected u32",
            ),
            (
                "invalid type: boolean `true`, expected a local id",
                "invalid type: boolean, expected a local id",
            ),
            (
                "invalid type: character ```, expected a string",
                "invalid type: character, expected a string",
            ),
            (
                r#"invalid type: string "a\"b`c, expected d", expected a boolean"#,
                "invalid type: string, expected a boolean",
            ),
            (
                "unknown variant `me@example.com`, expected `merge` or `remote_wins`",
                "unknown variant, expected `merge` or `remote_wins`",
            ),
            (
                "unknown variant `x`, expected y`, expected `hub` or `adventure`",
                "unknown variant, expected `hub` or `adventure`",
            ),
            // Nothing caller-supplied, or names rather than values: unchanged.
            ("missing field `account`", "missing field `account`"),
            (
                "unknown field `dryrun`, expected one of `account`, `mode`",
                "unknown field `dryrun`, expected one of `account`, `mode`",
            ),
            (
                "invalid length 2, expected an array of length 3",
                "invalid length 2, expected an array of length 3",
            ),
            // An unterminated value is dropped, not shown.
            ("invalid type: string \"12345678", "invalid type: string"),
        ] {
            assert_eq!(redact_values(message), expected, "{message}");
        }
    }

    #[test]
    fn invalid_params_never_echo_values() {
        for params in [
            json!({"glyph_account_id": 12_345_678}),
            json!({"glyph_account_id": "12345678", "display_name": 12_345_678}),
            json!({"glyph_account_id": "someone@example.com"}),
            json!({"glyph_account_id": "12345678", "display_name": "someone@example.com"}),
        ] {
            let error = Request::from_method_params("account.allow", Some(params)).unwrap_err();
            assert_eq!(error.code, AdminError::INVALID_PARAMS);
            for secret in ["12345678", "someone@example.com"] {
                assert!(!error.message.contains(secret), "{}", error.message);
                assert!(!error.to_string().contains(secret), "{error}");
            }
        }
        let error = Request::from_method_params(
            "import.apply",
            Some(json!({"account": 1, "mode": "someone@example.com",
                        "include_cornerstone": false, "dry_run": true})),
        )
        .unwrap_err();
        assert!(!error.message.contains("someone@example.com"), "{error}");
        assert!(error.message.contains("unknown variant"), "{error}");
    }

    #[test]
    fn quoting_escapes_and_truncates() {
        assert_eq!(quote_for_message("a\nb"), "\"a\\nb\"");
        assert_eq!(
            quote_for_message(&"y".repeat(41)),
            format!("\"{}...\"", "y".repeat(40))
        );
    }
}
