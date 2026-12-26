//! Reads `trvd.yaml`: the keys of `deploy/trvd.example.yaml`, deserialized with unknown keys
//! refused, then validated with every problem reported by its key path.

use std::collections::HashSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use serde::Deserialize;

pub use crate::world::tables::ContentSource;

/// Default location of the configuration file.
pub const DEFAULT_CONFIG_PATH: &str = "/etc/trvd/trvd.yaml";

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The user's own game install (read only).
    pub install: InstallConfig,
    /// Where game connections are accepted.
    pub listen: ListenConfig,
    /// World instance ports and the address handed to clients.
    pub world: WorldConfig,
    /// The SQLite database.
    #[serde(default)]
    pub store: StoreConfig,
    /// The admin socket used by trvctl.
    #[serde(default)]
    pub admin: AdminConfig,
    /// Source networks allowed to connect.
    #[serde(default)]
    pub access: AccessConfig,
    /// Official AuthServer endpoints for the import relay (unused by this build).
    #[serde(default)]
    pub relay: RelayConfig,
    /// Protocol profiles, schemas and key material.
    #[serde(default)]
    pub protocol: ProtocolConfig,
    /// Log filter and format.
    #[serde(default)]
    pub logging: LoggingConfig,
    /// Retired: read so that older configs still load, then ignored with a warning.
    #[serde(default)]
    pub golden: Option<GoldenConfig>,
    /// Connection-safety limits.
    #[serde(default)]
    pub limits: LimitsConfig,
    /// Timeouts and the keepalive cadence, in seconds.
    #[serde(default)]
    pub timeouts: TimeoutsConfig,
    /// The leaderboards' contests.
    #[serde(default)]
    pub leaderboards: LeaderboardsConfig,
    /// What trvd records of the client's calls, its own issues and what players use.
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    /// How trvd frames and relays what it sends, and the byte budget it warns about.
    #[serde(default)]
    pub network: NetworkConfig,
    /// Who may log in and how: Glyph tickets or trvd's own accounts.
    #[serde(default)]
    pub auth: AuthConfig,
}

/// `auth`: trvd as its own identity provider (`libre`, the default), with its sign-up rules, its
/// tickets and the key exchange.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AuthConfig {
    /// `glyph` or `libre`.
    pub mode: AuthMode,
    /// `off`, `invite` (a code from an admin) or `open` (anyone); `trvctl auth signup` switches
    /// it.
    pub signup: SignupMode,
    /// Whether each new sign-up waits for an admin's approval.
    pub approval: bool,
    /// Minutes a sign-up by first login has to be completed (its code or, in open sign-up, its
    /// name typed in the game's name box) before it lapses and its name is free again.
    pub signup_window: u32,
    /// Whether trvd's web page offers its sign-up form beside the game's own sign-up.
    pub web_signup: bool,
    /// How long a ticket trvd issues logs in, in hours.
    pub ticket_lifetime_h: u32,
    /// Whether a ticket's AS login must come from the address it was asked from.
    pub bind_ticket_address: bool,
    /// Where `trvd auth init` writes the ticket signing key and the key exchange's RSA key.
    pub secrets_dir: PathBuf,
    /// The address players' clients reach the login endpoint at, `https://host` (the launch
    /// kit's `[Auth] ServerAddress`); `None` without a kit.
    pub public_url: Option<String>,
    /// Proxies (Caddy, `tailscale serve`) whose `X-Forwarded-For` names the player's address.
    pub trusted_proxies: Vec<IpNet>,
    /// `off`, `allow` or `require`: the client's RSA key exchange at each connection's start.
    pub key_exchange: KeyExchangeMode,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            mode: AuthMode::Libre,
            signup: SignupMode::Invite,
            approval: false,
            signup_window: DEFAULT_SIGNUP_WINDOW_MIN,
            web_signup: false,
            ticket_lifetime_h: DEFAULT_TICKET_LIFETIME_H,
            bind_ticket_address: true,
            secrets_dir: PathBuf::from("/etc/trvd/auth"),
            public_url: None,
            trusted_proxies: Vec::new(),
            key_exchange: KeyExchangeMode::Off,
        }
    }
}

/// `auth.mode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    /// A ticket's account id against the allow-list, unchecked: for tests on a closed network.
    Glyph,
    /// trvd's own accounts: only tickets trvd signed log in.
    #[default]
    Libre,
}

/// `auth.signup`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignupMode {
    /// Nobody signs up; a setup code still sets an existing account's login.
    Off,
    /// A sign-up needs an invite code.
    #[default]
    Invite,
    /// Anyone may sign up.
    Open,
}

/// `auth.key_exchange`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyExchangeMode {
    /// A connection that starts with the exchange is refused.
    #[default]
    Off,
    /// A connection may start with the exchange.
    Allow,
    /// Every connection must start with it.
    Require,
}

/// `auth.signup_window`'s default: 15 minutes.
pub const DEFAULT_SIGNUP_WINDOW_MIN: u32 = 15;

/// `auth.signup_window`'s largest: a day.
pub const MAX_SIGNUP_WINDOW_MIN: u32 = 1440;

/// `auth.ticket_lifetime_h`'s default: 12 hours.
pub const DEFAULT_TICKET_LIFETIME_H: u32 = 12;

/// `auth.ticket_lifetime_h`'s largest: a week.
pub const MAX_TICKET_LIFETIME_H: u32 = 168;

/// `network`: how the world connection's frames and relays go out, and the optional budget the
/// byte accounting warns about (`trvctl net`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct NetworkConfig {
    /// One world frame per player per think (40 ms): the relays of a think, the `Confirm`s and
    /// `Ping` answers join, as the official server sent one frame about every 40.7 ms. Fewer,
    /// fuller packets for at most a think more latency. Off by default.
    pub frame_per_think: bool,
    /// A moving player's velocity goes to the others once it differs from the one they were last
    /// told by more than this, in blocks per second, 0 to 8. It is 1 by default, the client
    /// authority's own rule. 0 sends it with every movement update.
    pub velocity_deadband: f32,
    /// How many milliseconds of a connection's measured drain its outbox may hold before the
    /// movement relays waiting for it are replaced by newer ones, 0 (off: only past half the
    /// outbox) or 20 to 5000; 250 by default.
    pub outbox_latency_ms: u64,
    /// The bytes trvd may move in a period, both ways; warned about at 50, 75 and 90 %, never
    /// enforced. Absent (the default), none.
    pub budget: Option<BudgetConfig>,
}

impl Eq for NetworkConfig {}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            frame_per_think: false,
            velocity_deadband: crate::world::host::DEFAULT_VELOCITY_DEADBAND,
            outbox_latency_ms: u64::try_from(
                crate::world::host::DEFAULT_OUTBOX_LATENCY.as_millis(),
            )
            .unwrap_or(250),
            budget: None,
        }
    }
}

/// `network.budget`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetConfig {
    /// The bytes, in MiB, at least 1.
    pub mb: u64,
    /// `day` (the default) or `month`, in UTC.
    #[serde(default = "default_budget_period")]
    pub period: crate::traffic::BudgetPeriod,
}

fn default_budget_period() -> crate::traffic::BudgetPeriod {
    crate::traffic::BudgetPeriod::Day
}

/// The largest `network.velocity_deadband`, in blocks per second.
const MAX_VELOCITY_DEADBAND: f32 = 8.0;

/// The range of a non-zero `network.outbox_latency_ms`.
const OUTBOX_LATENCY_RANGE: std::ops::RangeInclusive<u64> = 20..=5000;

impl NetworkConfig {
    /// How the world host relays movement and hands world events out.
    pub(crate) fn relaying(&self) -> crate::world::host::Relaying {
        crate::world::host::Relaying {
            lanes: crate::world::host::LaneSettings {
                per_think: self.frame_per_think,
                latency: (self.outbox_latency_ms > 0)
                    .then(|| Duration::from_millis(self.outbox_latency_ms)),
            },
            velocity_deadband: (self.velocity_deadband > 0.0).then_some(self.velocity_deadband),
        }
    }

    /// The budget as the accounting takes it.
    #[must_use]
    pub fn budget(&self) -> Option<crate::Budget> {
        self.budget.map(|budget| crate::Budget {
            bytes: budget.mb.saturating_mul(1 << 20),
            period: budget.period,
        })
    }
}

/// `telemetry`: trvd's own record of the client calls it leaves unanswered, its potential
/// issues and what players use, in its own rotated files (`crate::telemetry`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TelemetryConfig {
    /// On by default; off, trvd counts nothing and writes no file.
    pub enabled: bool,
    /// Where the files go; `telemetry` beside `store.db_path` by default.
    pub dir: Option<PathBuf>,
    /// Seconds between writes, 60 to 3600.
    pub flush_every_s: u64,
    /// Days a file is kept, 1 to 365.
    pub keep_days: u32,
    /// The most the files take together, in MiB, 1 to 4096; the oldest go first.
    pub max_mb: u64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            dir: None,
            flush_every_s: 600,
            keep_days: 30,
            max_mb: 200,
        }
    }
}

/// `leaderboards`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeaderboardsConfig {
    /// Whether the weekly contests of data/leaderboards.yaml are listed and pay their rewards:
    /// on by default; off, the contests' window is empty.
    #[serde(default = "default_contests")]
    pub contests: bool,
}

impl Default for LeaderboardsConfig {
    fn default() -> Self {
        Self { contests: true }
    }
}

/// The `world` keys of the player sources that went when trvd came to build every player
/// itself; [`Config::parse`] names each one a file still has.
pub const REMOVED_WORLD_KEYS: [&str; 4] = [
    "player",
    "profile_template",
    "component_stubs",
    "class_templates",
];

/// The `world` key of map streaming that went when streaming came to forget a column that leaves
/// its circle and send it again when it comes back, as the official server does;
/// a notice that unloads nothing.
pub const REMOVED_STREAM_KEYS: [&str; 1] = ["map_unload"];

/// `install`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallConfig {
    /// The `Games/Trove/Live` directory of the install.
    pub path: PathBuf,
}

/// `listen`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListenConfig {
    /// AuthServer (and lobby) listeners, `ip:port`.
    #[serde(rename = "as")]
    pub as_addrs: Vec<SocketAddr>,
    /// Addresses every world instance binds, each on its own port.
    pub world: Vec<IpAddr>,
    /// The login endpoint and sign-up page (`auth.mode: libre`), `ip:port`, plain HTTP on a
    /// loopback, private or tailnet address only; empty, the default, serves none.
    #[serde(default)]
    pub auth: Vec<SocketAddr>,
    /// The metrics scrape endpoint (`GET /metrics`, Prometheus text, `crate::operations`),
    /// `ip:port`, on a loopback, private or tailnet address only; empty, the default, serves none.
    #[serde(default)]
    pub metrics: Vec<SocketAddr>,
}

/// `world`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    /// First world port. A world takes the lowest free port from here up, one per world, with
    /// no limit but port 65535 (instance `n` of the stored worlds, in world-id order, from 0, on
    /// `port_base + n`).
    #[serde(default = "default_port_base")]
    pub port_base: u16,
    /// Read but no longer used: it capped the world instances, and worlds now take ports
    /// without a limit. The key can go.
    #[serde(default)]
    pub port_count: Option<u16>,
    /// Minutes a hub or an adventure world lives from its making: past it newcomers get a fresh
    /// world and it goes once its last player has left; 0 keeps every world, 120 by default, ten
    /// years at most.
    #[serde(default = "default_world_lifetime")]
    pub lifetime: u64,
    /// Minutes an adventure world, the Sky Realm or the Shadow Tower's lobby may stay empty
    /// before it stops, its thread and port freed. It comes back as it was at its next visit
    /// within its lifetime (`libretrv_world::Registry::stop_idle`). 0 keeps them. It is 10 by
    /// default, ten years at most.
    #[serde(default = "default_world_idle_stop")]
    pub idle_stop: u64,
    /// How many adventure worlds trvd keeps made and waiting for their next visitors
    /// (`crate::travel::ready`), so that nobody waits while one is made. It makes them in quiet
    /// moments, those of the places visited last first; each takes some 20 to 30 MB and sleeps.
    /// 4 by default; 0 makes each at its first visit, 64 has every place's ready.
    #[serde(default = "default_keep_ready")]
    pub keep_ready: u16,
    /// Whether a world that falls asleep lets go of its ground's caches. Those are the encoded
    /// columns, the cell classes, the cell, cave and prop memos and the dungeons' cells. They are
    /// made again the same when a player comes back, at some CPU then. Off by default; on for a
    /// small machine.
    #[serde(default)]
    pub shed_on_rest: bool,
    /// Whether the Chaos Forge's weekly event (`itemupgradepicknewstats`) is on: each entry lists
    /// it as this week's, and a Chaos Forge forging then changes a piece's second stat too. Off by
    /// default; a calendar may turn it by the week instead.
    #[serde(default)]
    pub chaos_forge_event: bool,
    /// Whether a move far past the player's speed with no teleport, respawn or interaction before
    /// it is put back (`Correct`) once; any move past it is logged and counted either way, and
    /// told to the chat admins. On by default (the checks only log; they never kick).
    #[serde(default = "default_snap_back")]
    pub snap_back: bool,
    /// Whether every player counts as opted in to the e-mails, which an `emailoptinstatus`
    /// objective asks for (trvd holds no e-mail address; no install objective uses the type).
    /// Off by default.
    #[serde(default)]
    pub email_opt_in: bool,
    /// Address (IP literal or host name) put in the world assignment sent to clients.
    pub public_world_address: String,
    /// Where the block palette and the class table come from. trvd builds its players from the
    /// install's class and skin files, so it plays on `install` only: the placeholder serves dry
    /// runs on an install without archives ([`crate::startup::load_hub_entry`]).
    #[serde(default)]
    pub content: ContentSource,
    /// The hub entry: a `trv-world-entry/2` file cut from a redacted capture
    /// ([`crate::world::content::CapturedEntryContent`]). Needed by `hub: captured`.
    #[serde(default)]
    pub entry_content: Option<PathBuf>,
    /// Where the hub comes from ([`HubKind`]): `captured`, the entry of `entry_content`, or
    /// `archive`, built by trvd from the seasonal hub kits of `dungeon_archive`. Absent, `captured`
    /// when `entry_content` is set, else `archive` ([`WorldConfig::hub`]).
    #[serde(default)]
    pub hub: Option<HubKind>,
    /// Which hub kit `hub: archive` stamps: `auto`, the default, picks the season's or the
    /// running event's at startup (data/hub.yaml); a folder of the archive's `hub` folder
    /// (`2020_winter`) pins it.
    #[serde(default = "default_hub_season")]
    pub hub_season: String,
    /// The class a new player owns and starts in: a class file stem (`knight`, `gunslinger`,...).
    /// `knight` by default.
    #[serde(default = "default_starter_class")]
    pub starter_class: String,
    /// Puts each account trvd first loads holding nothing (no item, owned class or imported
    /// profile row) on the official new-account start (data/new_account.yaml,
    /// `libretrv_world::new_start`). That is 45-slot bags the store's `INVENTORY_EXPANSION` grows,
    /// a 45-slot build bag, 900 of each Primal block, 10 flux and the four discovery modules.
    /// These come beside the starter class and its weapon.
    #[serde(default = "default_new_account_start")]
    pub new_account_start: bool,
    /// New accounts begin in the tutorial. A new account's logins go to a tutorial world until it
    /// reaches the hub, and it picks its starter class there (not `starter_class`). An account on
    /// the new-account start does not hold what the tutorial gives until play gives it. That is
    /// the starter horse, the starter minecart and the basic fishing pole, which every other
    /// player owns.
    #[serde(default)]
    pub tutorial: bool,
    /// A cornerstone file (`trv-cornerstone/1`) that slot 0 of each new account holds from its
    /// start, so that its first claim raises it. An account whose slot 0 has a build keeps it.
    #[serde(default)]
    pub starter_cornerstone: Option<PathBuf>,
    /// The base stats every player gets (0x0E field 0): a `trv-base-stats/1` file; without
    /// it, trvd's own
    /// ([`crate::world::content::BaseStats::of`]).
    #[serde(default)]
    pub base_stats: Option<PathBuf>,
    /// Read but no longer used: a file of mob births.
    /// `!spawn` builds its mobs from the install's prefabs. The key can go
    /// ([`Config::warnings`]).
    #[serde(default)]
    pub spawn_templates: Option<PathBuf>,
    /// A folder of dungeon kits: its subfolders, each a
    /// `.dungeon` file with its piece blueprints, read as untrusted data within limits. The dungeon
    /// archive's is its `dungeon` folder. Absent (the default), the kits of `dungeon_archive`, or
    /// trvd's own lairs without it too.
    #[serde(default)]
    pub dungeons: Option<PathBuf>,
    /// The dungeon archive's `v2.06/blueprints/poi` folder, laid out as the game's: trvd reads
    /// the kits of its `lair` and `shrine` folders and the delve rooms of `geode/delve` (every
    /// biome's set, data/delves/rooms.yaml) as untrusted data, within limits.
    #[serde(default)]
    pub dungeon_archive: Option<PathBuf>,
    /// The size of every ore node against the official one, 0.25 to 8
    /// (`libretrv_world::adventure::ore::NodeScale`), in place of data/tuning.yaml's
    /// `ore.node_scale`. Absent (the default), the tuning's: 1, the official size.
    #[serde(default)]
    pub ore_node_scale: Option<libretrv_world::adventure::ore::NodeScale>,
    /// A folder of lair blueprints, `{biome}_{number}_{letter}.blueprint`
    /// each: one-piece lair kits in the biomes their names give, beside the kits of `dungeons` or
    /// trvd's own lairs. Read as untrusted data, within limits. Absent (the default), none.
    #[serde(default)]
    pub lairs: Option<PathBuf>,
    /// A folder of props (the peaceful hills' giant sunflowers),
    /// `{name}.blueprint` each with its family in `props.jsonl`: placed where data/harvest.yaml's
    /// `props` say. Read as untrusted data, within limits. Absent (the default), none.
    #[serde(default)]
    pub props: Option<PathBuf>,
    /// The live events (`snowfest`, `turkeytopia`, ...; data/kits.yaml `events` and
    /// data/adventure_worlds.yaml `events`): an event's dungeons are drawn, and its zone layers in
    /// force, only while it is listed. Empty (the default), none is.
    #[serde(default)]
    pub live_events: Vec<String>,
    /// The yearly event calendar (data/events.yaml, `crate::world::content::Calendar`): its
    /// events in the schedule and the Welcome screen, its live events in the worlds made, its
    /// seasons, bonuses and invasions. On by default; off, only `live_events` and `bonuses` are.
    #[serde(default = "default_calendar")]
    pub calendar: bool,
    /// Bonuses on all the time beside the calendar's (data/events.yaml `bonuses`:
    /// `double_star_bar`, `bonus_week`, `free_listing`, ...). Empty by default.
    #[serde(default)]
    pub bonuses: Vec<String>,
    /// Read but no longer used: a file of the store's books.
    /// The store answers from its class table and data/store.yaml. The key can go
    /// ([`Config::warnings`]).
    #[serde(default)]
    pub product_books: Option<PathBuf>,
    /// A store file of data/store.yaml's form (`crate::world::content::StoreData::with_file`),
    /// read at start over its rows. Absent (the default), the store sells data/store.yaml's rows.
    #[serde(default)]
    pub store: Option<PathBuf>,
    /// A folder whose world data files (`libretrv_world::data::Data::FILES`: tuning.yaml,
    /// loot.yaml, mobs.yaml, ...) trvd reads in place of the built-in ones, at start and at each
    /// `trvctl server reload` (`crate::reload`); a file it lacks is the built-in one.
    #[serde(default)]
    pub data_dir: Option<PathBuf>,
    /// Streams the hub's map columns past the entry's as players walk, flat ground beyond them
    /// ([`crate::world::columns`]). Off by default.
    #[serde(default)]
    pub map_stream: bool,
    /// How far around a player columns are streamed, in blocks, a circle of whole columns
    /// ([`libretrv_world::stream::within_reach`]). It is the player's draw distance instead when
    /// its client reports a smaller one (at least 96). A column is forgotten once the client may
    /// have dropped it ([`libretrv_world::stream`]), and goes again when it comes back. 16 to 512,
    /// 192 by default (the official hub's circle of 12 columns).
    #[serde(default = "default_map_stream_radius")]
    pub map_stream_radius: u32,
    /// The deflate level of the generated map columns trvd sends, 1 to 9
    /// (`libretrv_world::ColumnTerrain::set_deflate_level`): 6 by default, the official
    /// server's; 9 sends about 7 % fewer column bytes for about 0.3 ms more of a core per new
    /// column.
    #[serde(default = "default_column_deflate_level")]
    pub column_deflate_level: u32,
    /// Sends the frames of every map-data connection after the entry's map data compressed
    /// (flag 1), as the official server sent its map-data frames (`crate::world::mapdata`).
    /// That gives about 10 to 25 % fewer column bytes, for some 40 µs of CPU a column and
    /// about 300 KiB a player of zlib state. On by default; `false` sends them plain, as
    /// before.
    #[serde(default = "default_map_deflate")]
    pub map_deflate: bool,
    /// A map-column file in the `trv-map-columns/1` format: hub columns past the entry's
    /// ([`crate::world::columns::CapturedColumns`]). Needs
    /// `map_stream: true`. Absent (the default), every column past the entry's plaza is generated.
    #[serde(default)]
    pub map_columns: Option<PathBuf>,
    /// What lies past the hub's plaza ([`crate::world::columns::MapBeyond`]): `generated`, the
    /// default, generates the ground behind the plaza's captured columns; `captured` the captured.
    #[serde(default)]
    pub map_beyond: MapBeyondKind,
    /// The seed of the generated ground; 0 by default. Another seed gives other hills, so the
    /// world's stored edits behind the plaza then sit on other ground.
    #[serde(default)]
    pub map_seed: u64,
    /// The hub's plaza ([`HubPlazaKind`]): `captured`, the default, the plaza as captured;
    /// `blueprint` the dungeon archive's `e_g_start_cs` written over the plaza's columns
    /// (`libretrv_world::hub_plaza`), with `world.dungeon_archive` and `map_beyond: generated`.
    #[serde(default)]
    pub hub_plaza: HubPlazaKind,
    /// The geode hub trvd serves from the atlas and its portals (`crate::travel`). Absent, the
    /// default, their joins are refused.
    #[serde(default)]
    pub geode_hub: Option<GeodeHubConfig>,
    /// Whether players reach the Delves: the hub's private gateways and Public Delve Queue sign
    /// (`crate::delves`). On, the default; off, an admin's `/delve` still serves one.
    #[serde(default = "default_delves")]
    pub delves: bool,
    /// Optional: a folder of extra delve room templates.
    #[serde(default)]
    pub delve_rooms: Option<PathBuf>,
    /// Whether the geode hub's cave portals open caves (`crate::world::host::geode`): on, the
    /// default; their kits come from `dungeon_archive`.
    #[serde(default = "default_on")]
    pub geode_caves: bool,
    /// Whether the atlas's Shores of the Everdark items (levels 11 and 12) lead into the Everdark
    /// (data/adventure2/everdark.yaml): on, the default; off, their joins are refused.
    #[serde(default = "default_on")]
    pub everdark: bool,
    /// Whether the atlas's Drowned World items (levels 6 to 15) and its placed portals lead into
    /// the Drowned World (data/adventure2/drowned.yaml): on, the default; off, their joins are
    /// refused. Its structures, pads and kits come from `dungeons` and `dungeon_archive`.
    #[serde(default = "default_on")]
    pub drowned: bool,
    /// Whether the atlas's Cursed Skylands items (levels 8 to 15) and its placed portals lead into
    /// the Cursed Skylands (data/adventure2/skylands.yaml): on, the default; off, their joins are
    /// refused. Its Larges come from `dungeons`, its lairs and start pads from `dungeon_archive`.
    #[serde(default = "default_on")]
    pub skylands: bool,
    /// What a hit that takes a player to 0 does ([`libretrv_world::combat`]): `experimental`, the
    /// default, kills it and its client respawns it at the world's spawn; `off` knocks it out.
    #[serde(default)]
    pub player_death: PlayerDeath,
    /// What a move below the world does ([`libretrv_world::void_rescue`]): `teleport`, the
    /// default, puts the player back where it last stood; `off` lets it fall.
    #[serde(default)]
    pub void_rescue: libretrv_world::void_rescue::VoidRescue,
    /// Read but no longer used: it chose whether badges were earned or owned by all, and each
    /// account's own ownership decides that now. The key can go ([`Config::warnings`]).
    #[serde(default)]
    pub badges: Option<String>,
}

/// `world.geode_hub`: the geode hub's capture, cut as the hub's is.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeodeHubConfig {
    /// Its entry: a `trv-world-entry/2` file, as `world.entry_content`. Required.
    pub entry_content: PathBuf,
    /// Its map columns past the entry's, a `trv-map-columns/1` file, as `world.map_columns`; needs `world.map_stream: true`. Absent, flat ground past the
    /// entry's columns.
    #[serde(default)]
    pub map_columns: Option<PathBuf>,
}

/// `world.player_death`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerDeath {
    /// A hit to 0 kills; the player respawns when its client asks.
    #[default]
    Experimental,
    /// A hit to 0 is a knockout.
    Off,
}

/// `world.hub`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HubKind {
    /// The captured entry of `world.entry_content`.
    Captured,
    /// The hub trvd builds from the dungeon archive's hub kits
    /// (`crate::world::content::archive_hub`).
    Archive,
}

/// `world.hub_season`'s default: the date picks the kit.
pub const HUB_SEASON_AUTO: &str = "auto";

fn default_hub_season() -> String {
    HUB_SEASON_AUTO.to_owned()
}

/// `world.hub_plaza`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HubPlazaKind {
    /// The archive's plaza blueprint, where the archive holds it; the captured plaza otherwise.
    Blueprint,
    /// The plaza as captured, the default: the archive's blueprint isn't the plaza the
    /// official hub had in December.
    #[default]
    Captured,
}

/// `world.map_beyond`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MapBeyondKind {
    /// The plaza's columns as captured, generated ground behind them.
    #[default]
    Generated,
    /// The entry's columns, the captured ones past them and flat ground beyond.
    Captured,
}

impl WorldConfig {
    /// Where the hub comes from: `hub`, else `captured` with an `entry_content` and `archive`
    /// without.
    #[must_use]
    pub fn hub(&self) -> HubKind {
        self.hub.unwrap_or(if self.entry_content.is_some() {
            HubKind::Captured
        } else {
            HubKind::Archive
        })
    }

    /// The calendar the worlds run: data/events.yaml, on or off by `calendar`, with
    /// `live_events` and `bonuses` on beside it.
    #[must_use]
    pub fn calendar(&self) -> crate::world::content::Calendar {
        crate::world::content::Calendar::new(
            crate::world::content::CalendarData::builtin(),
            self.calendar,
            self.live_events.clone(),
            (self.bonuses.iter())
                .filter_map(|name| crate::world::content::Bonus::named(name))
                .collect(),
        )
    }

    /// `map_beyond` and `map_seed` as the server takes them.
    #[must_use]
    pub fn beyond(&self) -> crate::world::columns::MapBeyond {
        match self.map_beyond {
            MapBeyondKind::Generated => {
                crate::world::columns::MapBeyond::Generated(libretrv_world::GenSettings {
                    seed: self.map_seed,
                })
            }
            MapBeyondKind::Captured => crate::world::columns::MapBeyond::Captured,
        }
    }
}

/// `store`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreConfig {
    /// SQLite database file.
    #[serde(default = "default_db_path")]
    pub db_path: PathBuf,
    /// The folder of the database's backups (`trvctl server backup`); `backups` beside the
    /// database when absent.
    #[serde(default)]
    pub backup_dir: Option<PathBuf>,
    /// The newest backups kept, 1 to 1000.
    #[serde(default = "default_backup_keep")]
    pub backup_keep: u32,
    /// Hours between automatic backups, 0 to 168; 0, the default, writes none.
    #[serde(default)]
    pub backup_every_h: u32,
    /// Days the item ledger keeps each account's item moves (`trvctl economy`), 1 to 3650.
    #[serde(default = "default_item_log_days")]
    pub item_log_days: u32,
}

fn default_item_log_days() -> u32 {
    30
}

fn default_backup_keep() -> u32 {
    7
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            db_path: default_db_path(),
            backup_dir: None,
            backup_keep: default_backup_keep(),
            backup_every_h: 0,
            item_log_days: default_item_log_days(),
        }
    }
}

impl StoreConfig {
    /// The backups' plan (`crate::moderation`).
    #[must_use]
    pub fn backup_plan(&self) -> crate::moderation::BackupPlan {
        crate::moderation::BackupPlan {
            dir: self.backup_dir.clone(),
            keep: usize::try_from(self.backup_keep).unwrap_or(usize::MAX),
            every: (self.backup_every_h > 0)
                .then(|| Duration::from_secs(u64::from(self.backup_every_h) * 3600)),
        }
    }
}

/// `admin`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminConfig {
    /// The admin socket.
    #[serde(default = "default_admin_socket")]
    pub socket: PathBuf,
    /// Group that may use the socket (`null` for none: root and trvd's user only).
    #[serde(default = "default_admin_group")]
    pub group: Option<String>,
    /// Local account ids (as `trvctl account list` shows them) whose chat lines starting with
    /// `!` are admin commands (`!help` lists them); empty, the default, turns chat commands off.
    #[serde(default)]
    pub chat_accounts: Vec<i64>,
    /// The moderator socket, served while `mod_group` is set: the moderation methods alone
    /// (`libretrv_admin::MODERATOR_METHODS`), for its group and the admin socket's peers.
    #[serde(default = "default_mod_socket")]
    pub mod_socket: PathBuf,
    /// Group whose members moderate through `mod_socket` (`null`, the default: no moderator
    /// socket).
    #[serde(default)]
    pub mod_group: Option<String>,
    /// Local account ids whose `!` chat lines are moderation commands alone (`!kick`, `!mute`,
    /// `!ban`, `!reports` ...); `chat_accounts` hold them too.
    #[serde(default)]
    pub moderators: Vec<i64>,
    /// Days the address of each login is kept for an account's alt links (`account.record`,
    /// `access.deny --account`); 0 keeps none. Default 30.
    #[serde(default = "default_address_days")]
    pub address_days: u32,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            socket: default_admin_socket(),
            group: default_admin_group(),
            chat_accounts: Vec::new(),
            mod_socket: default_mod_socket(),
            mod_group: None,
            moderators: Vec::new(),
            address_days: default_address_days(),
        }
    }
}

/// `access`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessConfig {
    /// Networks whose clients may open AS, world and map-data connections.
    #[serde(default = "default_allowed_cidrs")]
    pub allowed_cidrs: Vec<IpNet>,
}

impl Default for AccessConfig {
    fn default() -> Self {
        Self {
            allowed_cidrs: default_allowed_cidrs(),
        }
    }
}

/// `relay`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayConfig {
    /// Official AuthServer endpoints for the import relay. This build has no relay and ignores
    /// them (with a warning when the list is not empty).
    #[serde(default)]
    pub upstream_as: Vec<SocketAddr>,
}

/// `protocol`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtocolConfig {
    /// `protocol/profiles`.
    #[serde(default = "default_profiles_dir")]
    pub profiles_dir: PathBuf,
    /// `protocol/schemas`.
    #[serde(default = "default_schemas_dir")]
    pub schemas_dir: PathBuf,
    /// Fallback key material (`*.yaml` files with `key_hex` and `iv_hex`), read only when the
    /// key and IV cannot be read from the install.
    #[serde(default = "default_secrets_dir")]
    pub secrets_dir: PathBuf,
}

impl Default for ProtocolConfig {
    fn default() -> Self {
        Self {
            profiles_dir: default_profiles_dir(),
            schemas_dir: default_schemas_dir(),
            secrets_dir: default_secrets_dir(),
        }
    }
}

/// `logging`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoggingConfig {
    /// `tracing` filter in `RUST_LOG` syntax.
    #[serde(default = "default_log_level")]
    pub level: String,
    /// Output format.
    #[serde(default)]
    pub format: LogFormat,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
            format: LogFormat::default(),
        }
    }
}

/// `logging.format`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Human-readable lines.
    #[default]
    Text,
    /// One JSON object per event.
    Json,
}

/// `golden`, retired.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenConfig {
    #[serde(default)]
    pub dir: Option<PathBuf>,
}

/// `limits`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsConfig {
    /// Most simultaneous connections (AS, world and map data together) from one source address.
    #[serde(default = "default_connections_per_ip")]
    pub connections_per_ip: u32,
    /// Largest client-to-server frame body accepted, in bytes; also the most one compressed
    /// client frame may inflate to.
    #[serde(default = "default_max_client_frame")]
    pub max_client_frame: u32,
    /// Largest frame (body and inflated payload) accepted before the connection has logged
    /// in, in bytes; at most `max_client_frame`.
    #[serde(default = "default_max_login_frame")]
    pub max_login_frame: u32,
    /// Frame and message anomalies tolerated on one connection before it is closed.
    #[serde(default = "default_max_anomalies")]
    pub max_anomalies: u32,
    /// Refused logins of unknown accounts kept in memory for `trvctl account pending`.
    #[serde(default = "default_pending_logins")]
    pub pending_logins: u32,
    /// The longest chat line relayed, in UTF-16 units as the client counts them; the client's own
    /// input holds 256. A longer one gets `$ChatError_TextTooLong`.
    #[serde(default = "default_chat_line")]
    pub chat_line: u32,
    /// Chat lines a session may send at once; past them, one more each `chat_refill_ms`, and a
    /// line beyond gets `$ChatError_TooManyMessages`. The accounts of `admin.chat_accounts` are
    /// spared.
    #[serde(default = "default_chat_burst")]
    pub chat_burst: u32,
    /// Milliseconds after which a session may send one more chat line, up to `chat_burst`.
    #[serde(default = "default_chat_refill_ms")]
    pub chat_refill_ms: u64,
    /// The most players logged in at once; a login past it waits in the login queue, told its
    /// place, until one leaves. Staff and `admin.chat_accounts` pass it. 0, the default, sets no
    /// cap and no queue.
    #[serde(default)]
    pub max_players: u32,
    /// The most players in one hub, adventure world or Sky Realm, those on their way in among
    /// them. The next goes to another world of its kind with room, made for it when there is none,
    /// which ends once empty.
    #[serde(default = "default_world_players")]
    pub world_players: u32,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            connections_per_ip: default_connections_per_ip(),
            max_client_frame: default_max_client_frame(),
            max_login_frame: default_max_login_frame(),
            max_anomalies: default_max_anomalies(),
            pending_logins: default_pending_logins(),
            chat_line: default_chat_line(),
            chat_burst: default_chat_burst(),
            chat_refill_ms: default_chat_refill_ms(),
            max_players: 0,
            world_players: default_world_players(),
        }
    }
}

fn default_world_players() -> u32 {
    crate::Limits::default()
        .world_players
        .map_or(0, |cap| u32::try_from(cap).unwrap_or(u32::MAX))
}

/// `timeouts`, in seconds.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeoutsConfig {
    /// From connect until the handshake and login are done.
    #[serde(default = "default_login_timeout")]
    pub login: u64,
    /// Client silence after which a connection counts as lost; 0 (the default) disables the
    /// check.
    #[serde(default = "default_idle_timeout")]
    pub idle: u64,
    /// How long data trvd sent may stay unacknowledged by the peer's TCP stack before the
    /// connection counts as dead (`TCP_USER_TIMEOUT`, and the `SO_KEEPALIVE` probe timing).
    #[serde(default = "default_dead_peer")]
    pub dead_peer: u64,
    /// Interval of the NET_KEEPALIVE messages trvd sends on the AS connection, the only one
    /// they travel on.
    #[serde(default = "default_keepalive")]
    pub keepalive: u64,
    /// How long a world assignment waits for the client's world connection.
    #[serde(default = "default_world_login_timeout")]
    pub world_login: u64,
    /// How long after a world change begins the client is told of its new world at the earliest,
    /// in milliseconds: 500 by default, 1330 the official server's. Never before the client left
    /// the old world, and after 1330 at the latest.
    #[serde(default = "default_world_change_ms")]
    pub world_change_ms: u64,
    /// Interval of the pings trvd sends on each map-data connection, in milliseconds: 527 by
    /// default, the official cadence.
    #[serde(default = "default_mapdata_ping_ms")]
    pub mapdata_ping_ms: u64,
    /// Only for a test of the real client's 120 s stage clock, never on a served server: the
    /// login step's answer of this name (`WORLD_DATA`, ..., [`crate::protocol::login_answer`]) is
    /// never sent, so the client's own clock ends the step.
    #[serde(default)]
    pub hold_answer: Option<String>,
}

impl Default for TimeoutsConfig {
    fn default() -> Self {
        Self {
            login: default_login_timeout(),
            idle: default_idle_timeout(),
            dead_peer: default_dead_peer(),
            keepalive: default_keepalive(),
            world_login: default_world_login_timeout(),
            world_change_ms: default_world_change_ms(),
            mapdata_ping_ms: default_mapdata_ping_ms(),
            hold_answer: None,
        }
    }
}

fn default_world_change_ms() -> u64 {
    u64::try_from(crate::protocol::WORLD_CHANGE.as_millis()).unwrap_or(u64::MAX)
}

/// The longest `timeouts.world_change_ms`: the official server's wait.
fn longest_world_change_ms() -> u64 {
    u64::try_from(crate::protocol::WORLD_INFO_AFTER_TRANSFER.as_millis()).unwrap_or(u64::MAX)
}

fn default_mapdata_ping_ms() -> u64 {
    u64::try_from(crate::protocol::MAPDATA_PING_PERIOD.as_millis()).unwrap_or(u64::MAX)
}

/// The shortest and longest map-data ping interval `timeouts.mapdata_ping_ms` takes, in ms.
const MAPDATA_PING_MS: std::ops::RangeInclusive<u64> = 100..=60_000;

fn default_contests() -> bool {
    true
}

fn default_port_base() -> u16 {
    37001
}

fn default_world_lifetime() -> u64 {
    120
}

/// The most minutes `world.lifetime` and `world.idle_stop` take: ten years.
const MAX_WORLD_MINUTES: u64 = 10 * 365 * 24 * 60;

fn default_map_deflate() -> bool {
    true
}

fn default_calendar() -> bool {
    true
}

fn default_snap_back() -> bool {
    true
}

fn default_delves() -> bool {
    true
}

fn default_on() -> bool {
    true
}

fn default_new_account_start() -> bool {
    true
}

fn default_world_idle_stop() -> u64 {
    10
}

fn default_keep_ready() -> u16 {
    4
}

fn default_map_stream_radius() -> u32 {
    crate::world::columns::STREAM_RADIUS
}

fn default_column_deflate_level() -> u32 {
    libretrv_content::kiwi::COLUMN_DEFLATE_LEVEL
}

fn default_starter_class() -> String {
    "knight".to_owned()
}

fn default_db_path() -> PathBuf {
    PathBuf::from("/var/lib/trvd/trvd.db")
}

fn default_admin_socket() -> PathBuf {
    PathBuf::from(libretrv_admin::DEFAULT_SOCKET_PATH)
}

fn default_admin_group() -> Option<String> {
    Some("trvd-admin".to_owned())
}

fn default_mod_socket() -> PathBuf {
    PathBuf::from(libretrv_admin::DEFAULT_MOD_SOCKET_PATH)
}

fn default_address_days() -> u32 {
    30
}

/// Loopback only: nobody else can connect until the configuration says so.
fn default_allowed_cidrs() -> Vec<IpNet> {
    vec![
        IpNet::V4(Ipv4Net::new_assert(Ipv4Addr::LOCALHOST, 8)),
        IpNet::V6(Ipv6Net::new_assert(Ipv6Addr::LOCALHOST, 128)),
    ]
}

fn default_profiles_dir() -> PathBuf {
    PathBuf::from("/usr/local/share/trv/protocol/profiles")
}

fn default_schemas_dir() -> PathBuf {
    PathBuf::from("/usr/local/share/trv/protocol/schemas")
}

fn default_secrets_dir() -> PathBuf {
    PathBuf::from("/etc/trvd/secrets")
}

fn default_log_level() -> String {
    "info".to_owned()
}

fn default_connections_per_ip() -> u32 {
    16
}

fn default_max_client_frame() -> u32 {
    1 << 20
}

fn default_max_login_frame() -> u32 {
    crate::protocol::DEFAULT_MAX_LOGIN_FRAME
}

fn default_max_anomalies() -> u32 {
    8
}

fn default_pending_logins() -> u32 {
    32
}

fn default_chat_line() -> u32 {
    crate::ChatLimits::default().line
}

fn default_chat_burst() -> u32 {
    crate::ChatLimits::default().burst
}

fn default_chat_refill_ms() -> u64 {
    u64::try_from(crate::ChatLimits::default().refill.as_millis()).unwrap_or(u64::MAX)
}

/// The most `limits.chat_line`, `limits.chat_burst` and `limits.chat_refill_ms` take.
const CHAT_LINE_MAX: u32 = 65_536;
const CHAT_BURST_MAX: u32 = 1_000;
const CHAT_REFILL_MS_MAX: u64 = 3_600_000;

fn default_login_timeout() -> u64 {
    30
}

/// No client-silence limit: the real client is never silent for long, and a limit would only add
/// a way to lose it. Dead peers are found by `dead_peer` instead.
fn default_idle_timeout() -> u64 {
    0
}

/// P1 treats 60 s without data as a lost connection; a peer whose TCP stack has acknowledged
/// nothing trvd sent for as long is gone.
fn default_dead_peer() -> u64 {
    60
}

/// The official AS sends a keepalive every 2.0 s and the client answers each with a ping.
/// But the client watches no silence: its `NET_KEEPALIVE` handler only echoes, and its
/// connections keep no receive timer (`FUN_140285100`, the network poll's three timer
/// lists).
fn default_keepalive() -> u64 {
    30
}

fn default_world_login_timeout() -> u64 {
    60
}

/// Highest accepted `limits.pending_logins`.
const MAX_PENDING_LOGINS: u32 = 1024;

/// The client gives up on a connection that stays silent this long (P1 treats 60 s without data
/// as a lost connection), so trvd's keepalive
/// interval must stay below it.
const CLIENT_SILENCE_LIMIT_SECS: u64 = 60;

/// One problem in the configuration, located by its key path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigIssue {
    /// Dotted key path, e.g. `world.port_base` or `listen.as[1]`.
    pub key: String,
    /// What is wrong (never quotes a secret; the file holds none).
    pub message: String,
}

impl fmt::Display for ConfigIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.message)
    }
}

/// Why a configuration could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The YAML does not fit the configuration's shape (unknown key, wrong type, missing
    /// required key). The message names the key path where the parser knows it, and every key of
    /// [`REMOVED_WORLD_KEYS`] the file still has.
    #[error("{}: {message}", path.display())]
    Parse {
        /// The file.
        path: PathBuf,
        /// The parser's message.
        message: String,
    },
    /// The values are inconsistent or out of range.
    #[error("{}: {} problem(s):{}", path.display(), issues.len(), DisplayIssues(issues))]
    Invalid {
        /// The file.
        path: PathBuf,
        /// Every problem found.
        issues: Vec<ConfigIssue>,
    },
}

impl ConfigError {
    /// The validation problems, if this is a validation error.
    #[must_use]
    pub fn issues(&self) -> &[ConfigIssue] {
        match self {
            Self::Invalid { issues, .. } => issues,
            _ => &[],
        }
    }
}

struct DisplayIssues<'a>(&'a [ConfigIssue]);

impl fmt::Display for DisplayIssues<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for issue in self.0 {
            write!(f, "\n  {issue}")?;
        }
        Ok(())
    }
}

impl Config {
    /// Reads, parses and validates a configuration file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text, path)
    }

    /// Parses and validates configuration text; `origin` names it in errors.
    pub fn parse(text: &str, origin: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let origin = origin.as_ref();
        // A removed key is an unknown field to serde, which names only the first one it meets and
        // offers no reason: name them all, with what replaced them.
        let config: Self = serde_norway::from_str(text).map_err(|error| ConfigError::Parse {
            path: origin.to_owned(),
            message: removed_keys(text).unwrap_or_else(|| error.to_string()),
        })?;
        let issues = config.issues();
        if issues.is_empty() {
            Ok(config)
        } else {
            Err(ConfigError::Invalid {
                path: origin.to_owned(),
                issues,
            })
        }
    }

    /// Every validation problem, in key order; empty for a usable configuration.
    #[must_use]
    pub fn issues(&self) -> Vec<ConfigIssue> {
        let mut issues = Issues::default();
        self.check_install(&mut issues);
        self.check_listen(&mut issues);
        self.check_world(&mut issues);
        self.check_store_admin(&mut issues);
        self.check_access(&mut issues);
        self.check_protocol(&mut issues);
        self.check_logging(&mut issues);
        self.check_limits(&mut issues);
        self.check_timeouts(&mut issues);
        self.check_telemetry(&mut issues);
        self.check_store(&mut issues);
        self.check_network(&mut issues);
        self.check_auth(&mut issues);
        issues.0
    }

    fn check_auth(&self, issues: &mut Issues) {
        let auth = &self.auth;
        if !(1..=MAX_TICKET_LIFETIME_H).contains(&auth.ticket_lifetime_h) {
            issues.push(
                "auth.ticket_lifetime_h",
                format!("must be 1 to {MAX_TICKET_LIFETIME_H} hours"),
            );
        }
        if !(1..=MAX_SIGNUP_WINDOW_MIN).contains(&auth.signup_window) {
            issues.push(
                "auth.signup_window",
                format!("must be 1 to {MAX_SIGNUP_WINDOW_MIN} minutes"),
            );
        }
        if auth.secrets_dir.as_os_str().is_empty() {
            issues.push("auth.secrets_dir", "must name a directory");
        }
        if let Some(url) = &auth.public_url
            && let Err(why) = check_public_url(url)
        {
            issues.push("auth.public_url", why);
        }
        for (index, addr) in self.listen.metrics.iter().enumerate() {
            let key = format!("listen.metrics[{index}]");
            if addr.port() == 0 {
                issues.push(key, "port 0 is not allowed: the scraper names the port");
            } else if !is_private_address(addr.ip()) {
                issues.push(
                    key,
                    format!(
                        "{} is not a loopback, private or tailnet address",
                        addr.ip()
                    ),
                );
            }
        }
        if !(1..=3650).contains(&self.store.item_log_days) {
            issues.push("store.item_log_days", "must be 1 to 3650");
        }
        if let Some(dir) = &self.world.data_dir
            && !dir.is_dir()
        {
            issues.push(
                "world.data_dir",
                format!("{} is not a folder", dir.display()),
            );
        }
        for (index, addr) in self.listen.auth.iter().enumerate() {
            let key = format!("listen.auth[{index}]");
            if addr.port() == 0 {
                issues.push(
                    key,
                    "port 0 is not allowed: the clients' launch kit names the port",
                );
            } else if !is_private_address(addr.ip()) {
                issues.push(
                    key,
                    format!(
                        "{} is not a loopback, private or tailnet address: the login endpoint \
                         speaks plain HTTP, so put Caddy or tailscale serve in front for HTTPS \
                         and bind it on loopback",
                        addr.ip()
                    ),
                );
            }
        }
    }

    fn check_network(&self, issues: &mut Issues) {
        let network = &self.network;
        let deadband = network.velocity_deadband;
        if !(0.0..=MAX_VELOCITY_DEADBAND).contains(&deadband) {
            issues.push(
                "network.velocity_deadband",
                format!("must be 0 to {MAX_VELOCITY_DEADBAND} blocks per second"),
            );
        }
        let latency = network.outbox_latency_ms;
        if latency != 0 && !OUTBOX_LATENCY_RANGE.contains(&latency) {
            issues.push(
                "network.outbox_latency_ms",
                format!(
                    "must be 0 (off) or {} to {} ms",
                    OUTBOX_LATENCY_RANGE.start(),
                    OUTBOX_LATENCY_RANGE.end()
                ),
            );
        }
        if network.budget.is_some_and(|budget| budget.mb == 0) {
            issues.push("network.budget.mb", "must be at least 1 MiB");
        }
    }

    /// Where the telemetry files go: `telemetry.dir`, else `telemetry` beside the database.
    #[must_use]
    pub fn telemetry_dir(&self) -> PathBuf {
        self.telemetry.dir.clone().unwrap_or_else(|| {
            let parent = self.store.db_path.parent().unwrap_or_else(|| Path::new(""));
            parent.join("telemetry")
        })
    }

    /// The `telemetry` section as the server uses it.
    #[must_use]
    pub fn telemetry_settings(&self) -> crate::telemetry::TelemetrySettings {
        let telemetry = &self.telemetry;
        crate::telemetry::TelemetrySettings {
            enabled: telemetry.enabled,
            dir: Some(self.telemetry_dir()),
            flush_every: Duration::from_secs(telemetry.flush_every_s),
            keep_days: telemetry.keep_days,
            max_bytes: telemetry.max_mb.saturating_mul(1 << 20),
            ..crate::telemetry::TelemetrySettings::default()
        }
    }

    /// Non-fatal observations worth logging at startup and printing in `check-config`.
    #[must_use]
    pub fn warnings(&self) -> Vec<ConfigIssue> {
        let mut warnings = Issues::default();
        if self.world.port_count.is_some() {
            warnings.push(
                "world.port_count",
                "no longer used: a world takes the lowest free port from world.port_base up, \
                 with no limit; the key can go",
            );
        }
        if self.world.badges.is_some() {
            warnings.push(
                "world.badges",
                "no longer used: each account's own ownership decides its badges; the key can go",
            );
        }
        if self.world.spawn_templates.is_some() {
            warnings.push(
                "world.spawn_templates",
                "no longer used: !spawn builds its mobs from the install's prefabs; the key can go",
            );
        }
        if self.world.product_books.is_some() {
            warnings.push(
                "world.product_books",
                "no longer used: the store answers from its class table and data/store.yaml; the \
                 key can go",
            );
        }
        if self.golden.is_some() {
            warnings.push("golden", "no longer used; the key can go");
        }
        if !self.relay.upstream_as.is_empty() {
            warnings.push(
                "relay.upstream_as",
                "this build has no import relay; the list is ignored",
            );
        }
        let address = &self.world.public_world_address;
        if let Ok(ip) = address.parse::<IpAddr>() {
            let listened = self
                .listen
                .world
                .iter()
                .any(|listen| *listen == ip || listen.is_unspecified());
            if !listened {
                warnings.push(
                    "world.public_world_address",
                    format!(
                        "{ip} is not among listen.world; clients are sent to an address trvd does \
                         not listen on (fine only behind a port forward)"
                    ),
                );
            }
            if ip.is_loopback() && self.listen.world.iter().any(|listen| !listen.is_loopback()) {
                warnings.push(
                    "world.public_world_address",
                    "a loopback address only works for a client on this host",
                );
            }
        } else {
            warnings.push(
                "world.public_world_address",
                format!(
                    "{address} is a host name: the client resolves it itself, so it must resolve \
                     to this server on every player's machine"
                ),
            );
        }
        if !self.listen.auth.is_empty() && self.auth.mode == AuthMode::Glyph {
            warnings.push(
                "listen.auth",
                "with auth.mode: glyph the login endpoint signs nobody up and issues no ticket; \
                 it serves once auth.mode is libre",
            );
        }
        if self.listen.auth.is_empty() && self.auth.mode == AuthMode::Libre {
            warnings.push(
                "listen.auth",
                "is empty: with auth.mode: libre nobody can sign up or log in through the game's \
                 window; only `trvctl auth ticket` tickets log in",
            );
        }
        if self.world.map_seed != 0 && self.world.map_beyond == MapBeyondKind::Captured {
            warnings.push(
                "world.map_seed",
                "has no effect with world.map_beyond: captured, which generates no ground",
            );
        }
        warnings.0
    }

    /// The `limits` and `timeouts` sections as the server uses them.
    #[must_use]
    pub fn runtime_limits(&self) -> (crate::Limits, crate::Timeouts) {
        // A cap of 0 is none.
        let cap = |n: u32| (n > 0).then(|| usize::try_from(n).unwrap_or(usize::MAX));
        let limits = crate::Limits {
            connections_per_ip: self.limits.connections_per_ip,
            max_client_frame: self.limits.max_client_frame,
            max_login_frame: self.limits.max_login_frame,
            max_anomalies: self.limits.max_anomalies,
            pending_logins: usize::try_from(self.limits.pending_logins).unwrap_or(usize::MAX),
            chat: crate::ChatLimits {
                line: self.limits.chat_line,
                burst: self.limits.chat_burst,
                refill: Duration::from_millis(self.limits.chat_refill_ms),
            },
            max_players: cap(self.limits.max_players),
            world_players: cap(self.limits.world_players),
        };
        let timeouts = crate::Timeouts {
            login: Duration::from_secs(self.timeouts.login),
            idle: (self.timeouts.idle > 0).then(|| Duration::from_secs(self.timeouts.idle)),
            dead_peer: Duration::from_secs(self.timeouts.dead_peer),
            keepalive: Duration::from_secs(self.timeouts.keepalive),
            world_login: Duration::from_secs(self.timeouts.world_login),
            world_change: Duration::from_millis(self.timeouts.world_change_ms),
            mapdata_ping: Duration::from_millis(self.timeouts.mapdata_ping_ms),
            hold_answer: (self.timeouts.hold_answer.as_deref())
                .and_then(crate::protocol::login_answer),
            ..crate::Timeouts::default()
        };
        (limits, timeouts)
    }

    fn check_install(&self, issues: &mut Issues) {
        if self.install.path.as_os_str().is_empty() {
            issues.push("install.path", "must name the Games/Trove/Live directory");
        }
    }

    fn check_listen(&self, issues: &mut Issues) {
        if self.listen.as_addrs.is_empty() {
            issues.push("listen.as", "must list at least one ip:port");
        }
        let mut seen = HashSet::new();
        for (index, addr) in self.listen.as_addrs.iter().enumerate() {
            if !seen.insert(*addr) {
                issues.push(
                    format!("listen.as[{index}]"),
                    format!("{addr} is listed twice"),
                );
            }
            if addr.port() == 0 {
                issues.push(
                    format!("listen.as[{index}]"),
                    "port 0 is not allowed: the client's launch argument fixes the AS port",
                );
            }
        }
        if self.listen.world.is_empty() {
            issues.push("listen.world", "must list at least one address");
        }
        let mut seen = HashSet::new();
        for (index, ip) in self.listen.world.iter().enumerate() {
            if !seen.insert(*ip) {
                issues.push(
                    format!("listen.world[{index}]"),
                    format!("{ip} is listed twice"),
                );
            }
        }
    }

    fn check_world(&self, issues: &mut Issues) {
        let world = &self.world;
        if world.port_base == 0 {
            issues.push(
                "world.port_base",
                "must be 1 to 65535 (OS-assigned ports exist for tests only)",
            );
        }
        for (index, addr) in self.listen.as_addrs.iter().enumerate() {
            if world.port_base != 0 && addr.port() >= world.port_base {
                issues.push(
                    format!("listen.as[{index}]"),
                    format!(
                        "port {} is not below world.port_base {}: the worlds take every port \
                         from there up",
                        addr.port(),
                        world.port_base
                    ),
                );
            }
        }
        if let Err(message) = check_public_address(&world.public_world_address) {
            issues.push("world.public_world_address", message);
        }
        // trvd turns them into seconds, which a larger number would overflow.
        for (key, minutes) in [
            ("world.lifetime", world.lifetime),
            ("world.idle_stop", world.idle_stop),
        ] {
            if minutes > MAX_WORLD_MINUTES {
                issues.push(
                    key,
                    format!("must not exceed ten years ({MAX_WORLD_MINUTES} minutes); 0 keeps"),
                );
            }
        }
        // Nothing of a captured profile reaches a player, so no listen address is refused for the
        // entry.
        match (world.hub(), &world.entry_content) {
            (HubKind::Captured, None) => issues.push(
                "world.entry_content",
                "must name a trv-world-entry/2 file for world.hub: captured",
            ),
            (_, Some(path)) if path.as_os_str().is_empty() => {
                issues.push("world.entry_content", "must name a trv-world-entry/2 file");
            }
            _ => {}
        }
        if world.hub() == HubKind::Archive {
            if world.dungeon_archive.is_none() {
                issues.push(
                    "world.dungeon_archive",
                    "world.hub: archive builds the hub from the dungeon archive's hub kits: name \
                     its v2.06/blueprints/poi folder, or set world.entry_content",
                );
            }
            if world.map_beyond != MapBeyondKind::Generated {
                issues.push(
                    "world.map_beyond",
                    "world.hub: archive needs generated: no captured ground lies past its kit",
                );
            }
        }
        let season = &world.hub_season;
        let folder = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if season.is_empty() || !season.chars().all(folder) {
            issues.push(
                "world.hub_season",
                format!("{season:?} is not auto or a hub kit's folder (2020_winter)"),
            );
        }
        issues.empty_paths(&[
            (
                "world.base_stats",
                &world.base_stats,
                "a trv-base-stats/1 file",
            ),
            (
                "world.starter_cornerstone",
                &world.starter_cornerstone,
                "a trv-cornerstone/1 file",
            ),
            (
                "world.dungeons",
                &world.dungeons,
                "a folder of dungeon kits",
            ),
            (
                "world.dungeon_archive",
                &world.dungeon_archive,
                "the dungeon archive's v2.06/blueprints/poi folder",
            ),
            ("world.lairs", &world.lairs, "a folder of lair blueprints"),
            ("world.props", &world.props, "a props folder with its index"),
        ]);
        let kits = &libretrv_world::data::KitData::builtin().events;
        let zones = &libretrv_world::worlds::official::AdventureWorlds::builtin().events;
        for event in &world.live_events {
            if !kits.contains_key(event) && !zones.contains_key(event) {
                let known: std::collections::BTreeSet<&str> = kits
                    .keys()
                    .chain(zones.keys())
                    .map(String::as_str)
                    .collect();
                let known = known.into_iter().collect::<Vec<_>>().join(", ");
                issues.push(
                    "world.live_events",
                    format!("{event:?} is not an event trvd knows ({known})"),
                );
            }
        }
        for bonus in &world.bonuses {
            if crate::world::content::Bonus::named(bonus).is_none() {
                let data = crate::world::content::CalendarData::builtin();
                let known: Vec<String> = (data.bonuses.keys())
                    .filter_map(|bonus| serde_norway::to_string(bonus).ok())
                    .map(|name| name.trim().to_owned())
                    .collect();
                issues.push(
                    "world.bonuses",
                    format!("{bonus:?} is not a bonus trvd knows ({})", known.join(", ")),
                );
            }
        }
        issues.empty_paths(&[(
            "world.store",
            &world.store,
            "a file of data/store.yaml's form",
        )]);
        let stem = &world.starter_class;
        if !crate::world::classes::CLASS_NUMBERS
            .iter()
            .any(|(_, known)| known == stem)
        {
            issues.push(
                "world.starter_class",
                format!("{stem:?} is not a class file stem (knight, gunslinger, ...)"),
            );
        }
        if world
            .map_columns
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            issues.push(
                "world.map_columns",
                "must name a trv-map-columns/1 file, or be left out",
            );
        } else if world.map_columns.is_some() && !world.map_stream {
            issues.push(
                "world.map_columns",
                "needs world.map_stream: true: the captured columns are streamed past the entry's",
            );
        }
        if let Some(geode) = &world.geode_hub {
            if geode.entry_content.as_os_str().is_empty() {
                issues.push(
                    "world.geode_hub.entry_content",
                    "must name a trv-world-entry/2 file",
                );
            }
            match &geode.map_columns {
                Some(path) if path.as_os_str().is_empty() => issues.push(
                    "world.geode_hub.map_columns",
                    "must name a trv-map-columns/1 file, or be left out",
                ),
                Some(_) if !world.map_stream => issues.push(
                    "world.geode_hub.map_columns",
                    "needs world.map_stream: true: the captured columns are streamed past the \
                     entry's",
                ),
                _ => {}
            }
        }
        // The tutorial is the new-account start's first world, and every step of it after the
        // first needs a target the archive's spawn pads stand.
        if world.tutorial && !world.new_account_start {
            issues.push(
                "world.tutorial",
                "needs world.new_account_start: true: the tutorial is the new-account start's",
            );
        }
        if world.tutorial && world.dungeon_archive.is_none() {
            issues.push(
                "world.tutorial",
                "needs world.dungeon_archive: the tutorial world's village, Qubeslys and outposts \
                 are the archive's spawn pads, and without them a new account stays at its second \
                 step",
            );
        }
        if !(1..=9).contains(&world.column_deflate_level) {
            issues.push(
                "world.column_deflate_level",
                format!("must be 1 to 9, not {}", world.column_deflate_level),
            );
        }
        let range = crate::world::columns::STREAM_RADIUS_RANGE;
        if !range.contains(&world.map_stream_radius) {
            issues.push(
                "world.map_stream_radius",
                format!(
                    "must be {} to {} blocks, not {}",
                    range.start(),
                    range.end(),
                    world.map_stream_radius
                ),
            );
        }
    }

    fn check_store_admin(&self, issues: &mut Issues) {
        if self.store.db_path.as_os_str().is_empty() {
            issues.push("store.db_path", "must name the database file");
        }
        if self.admin.socket.as_os_str().is_empty() {
            issues.push("admin.socket", "must name the socket path");
        }
        // sun_path holds 108 bytes including the terminating NUL.
        if self.admin.socket.as_os_str().len() > 107 {
            issues.push(
                "admin.socket",
                "is longer than a Unix socket path may be (107 bytes)",
            );
        }
        if let Some(group) = &self.admin.group
            && (group.is_empty() || group.contains([':', '\n', '\0']))
        {
            issues.push(
                "admin.group",
                "must be a group name (or null for no admin group)",
            );
        }
        if let Some(group) = &self.admin.mod_group
            && (group.is_empty() || group.contains([':', '\n', '\0']))
        {
            issues.push(
                "admin.mod_group",
                "must be a group name (or null for no moderator socket)",
            );
        }
        if self.admin.mod_group.is_some() {
            if self.admin.mod_socket.as_os_str().len() > 107 {
                issues.push(
                    "admin.mod_socket",
                    "is longer than a Unix socket path may be (107 bytes)",
                );
            }
            if self.admin.mod_socket == self.admin.socket {
                issues.push("admin.mod_socket", "must not be admin.socket");
            }
        }
        for (list, ids) in [
            ("chat_accounts", &self.admin.chat_accounts),
            ("moderators", &self.admin.moderators),
        ] {
            let mut seen = HashSet::new();
            for (index, id) in ids.iter().enumerate() {
                let key = format!("admin.{list}[{index}]");
                if *id < 1 {
                    issues.push(
                        key,
                        "must be a local account id, 1 or more (`trvctl account list`, column ID)",
                    );
                } else if !seen.insert(*id) {
                    issues.push(key, format!("account {id} is listed twice"));
                }
            }
        }
    }

    fn check_access(&self, issues: &mut Issues) {
        if self.access.allowed_cidrs.is_empty() {
            issues.push(
                "access.allowed_cidrs",
                "is empty, so no client could connect; list 127.0.0.0/8 at least",
            );
        }
    }

    fn check_protocol(&self, issues: &mut Issues) {
        for (key, path) in [
            ("protocol.profiles_dir", &self.protocol.profiles_dir),
            ("protocol.schemas_dir", &self.protocol.schemas_dir),
            ("protocol.secrets_dir", &self.protocol.secrets_dir),
        ] {
            if path.as_os_str().is_empty() {
                issues.push(key, "must name a directory");
            }
        }
    }

    fn check_logging(&self, issues: &mut Issues) {
        if let Err(error) = tracing_subscriber::EnvFilter::try_new(&self.logging.level) {
            issues.push(
                "logging.level",
                format!("not a tracing filter ({error}); e.g. info or info,trvd=debug"),
            );
        }
    }

    fn check_limits(&self, issues: &mut Issues) {
        let limits = &self.limits;
        if limits.connections_per_ip == 0 {
            issues.push("limits.connections_per_ip", "must be at least 1");
        }
        if !(16..=libretrv_frame::MAX_BODY_LEN).contains(&limits.max_client_frame) {
            issues.push(
                "limits.max_client_frame",
                format!("must be 16 to {} bytes", libretrv_frame::MAX_BODY_LEN),
            );
        }
        if limits.max_login_frame < 16 || limits.max_login_frame > limits.max_client_frame {
            issues.push(
                "limits.max_login_frame",
                format!(
                    "must be 16 to limits.max_client_frame ({} bytes)",
                    limits.max_client_frame
                ),
            );
        }
        if limits.max_anomalies == 0 {
            issues.push("limits.max_anomalies", "must be at least 1");
        }
        if !(1..=MAX_PENDING_LOGINS).contains(&limits.pending_logins) {
            issues.push(
                "limits.pending_logins",
                format!("must be 1 to {MAX_PENDING_LOGINS}"),
            );
        }
        if !(1..=CHAT_LINE_MAX).contains(&limits.chat_line) {
            issues.push("limits.chat_line", format!("must be 1 to {CHAT_LINE_MAX}"));
        }
        if !(1..=CHAT_BURST_MAX).contains(&limits.chat_burst) {
            issues.push(
                "limits.chat_burst",
                format!("must be 1 to {CHAT_BURST_MAX}"),
            );
        }
        if !(1..=CHAT_REFILL_MS_MAX).contains(&limits.chat_refill_ms) {
            issues.push(
                "limits.chat_refill_ms",
                format!("must be 1 to {CHAT_REFILL_MS_MAX}"),
            );
        }
    }

    fn check_store(&self, issues: &mut Issues) {
        let store = &self.store;
        issues.empty_paths(&[("store.backup_dir", &store.backup_dir, "a directory")]);
        if !(1..=1000).contains(&store.backup_keep) {
            issues.push("store.backup_keep", "must be 1 to 1000");
        }
        if store.backup_every_h > 168 {
            issues.push("store.backup_every_h", "must be 0 to 168");
        }
    }

    fn check_telemetry(&self, issues: &mut Issues) {
        let telemetry = &self.telemetry;
        issues.empty_paths(&[("telemetry.dir", &telemetry.dir, "a directory")]);
        for (key, value, range) in [
            (
                "telemetry.flush_every_s",
                telemetry.flush_every_s,
                60..=3600,
            ),
            (
                "telemetry.keep_days",
                u64::from(telemetry.keep_days),
                1..=365,
            ),
            ("telemetry.max_mb", telemetry.max_mb, 1..=4096),
        ] {
            if !range.contains(&value) {
                issues.push(key, format!("must be {} to {}", range.start(), range.end()));
            }
        }
    }

    fn check_timeouts(&self, issues: &mut Issues) {
        let timeouts = &self.timeouts;
        if timeouts.login == 0 {
            issues.push("timeouts.login", "must be at least 1 second");
        }
        if timeouts.keepalive == 0 || timeouts.keepalive >= CLIENT_SILENCE_LIMIT_SECS {
            issues.push(
                "timeouts.keepalive",
                format!(
                    "must be 1 to {} seconds: the client treats {CLIENT_SILENCE_LIMIT_SECS} s of \
                     silence as a lost connection",
                    CLIENT_SILENCE_LIMIT_SECS - 1
                ),
            );
        }
        if timeouts.idle > 0 && timeouts.keepalive >= timeouts.idle {
            issues.push(
                "timeouts.keepalive",
                "must be below timeouts.idle: the client's answers to the keepalives are all it \
                 sends on the AS connection",
            );
        }
        if timeouts.world_login == 0 {
            issues.push("timeouts.world_login", "must be at least 1 second");
        }
        if timeouts.dead_peer == 0 {
            issues.push(
                "timeouts.dead_peer",
                "must be at least 1 second: it is how dead peers are found",
            );
        }
        if let Some(name) = &timeouts.hold_answer
            && crate::protocol::login_answer(name).is_none()
        {
            issues.push(
                "timeouts.hold_answer",
                format!(
                    "must name a login step's answer, one of {}",
                    crate::protocol::LOGIN_ANSWERS.join(", ")
                ),
            );
        }
        if timeouts.world_change_ms > longest_world_change_ms() {
            issues.push(
                "timeouts.world_change_ms",
                format!("must be 0 to {} ms", longest_world_change_ms()),
            );
        }
        if !MAPDATA_PING_MS.contains(&timeouts.mapdata_ping_ms) {
            issues.push(
                "timeouts.mapdata_ping_ms",
                format!(
                    "must be {} to {} ms",
                    MAPDATA_PING_MS.start(),
                    MAPDATA_PING_MS.end()
                ),
            );
        }
        for (key, value) in [
            ("timeouts.login", timeouts.login),
            ("timeouts.idle", timeouts.idle),
            ("timeouts.dead_peer", timeouts.dead_peer),
            ("timeouts.keepalive", timeouts.keepalive),
            ("timeouts.world_login", timeouts.world_login),
        ] {
            if value > 86_400 {
                issues.push(key, "must not exceed one day (86400 s)");
            }
        }
    }
}

/// An IP literal (not unspecified or multicast) or a DNS host name.
/// Whether the login endpoint may listen on `ip` in plain HTTP: loopback, private (RFC 1918,
/// IPv6 unique local) or the tailnet's shared range (100.64.0.0/10).
fn is_private_address(ip: IpAddr) -> bool {
    match crate::net::canonical_ip(ip) {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback() || ip.is_private() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// `auth.public_url` must be `http://host[:port]` or `https://host[:port]`, nothing after: the
/// client posts to `{ServerAddress}/auth/v1_2`.
fn check_public_url(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or("must start with https:// (or http:// on a private network)")?;
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ']) {
        return Err(
            "must be the scheme and host[:port] only, without a path or a trailing /".into(),
        );
    }
    Ok(())
}

fn check_public_address(address: &str) -> Result<(), String> {
    if address.is_empty() {
        return Err("must be the IP address or host name clients connect to".to_owned());
    }
    if let Ok(ip) = address.parse::<IpAddr>() {
        if ip.is_unspecified() || ip.is_multicast() {
            return Err(format!("{ip} cannot be connected to"));
        }
        return Ok(());
    }
    let valid_label = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if address.len() <= 253 && address.split('.').all(valid_label) {
        Ok(())
    } else {
        Err("is neither an IP address nor a host name".to_owned())
    }
}

/// What a configuration is told whose `world` section still has keys of [`REMOVED_WORLD_KEYS`]
/// or [`REMOVED_STREAM_KEYS`], naming them in file order, the player keys first; `None` when it
/// has none, or does not read as YAML.
fn removed_keys(text: &str) -> Option<String> {
    let value: serde_norway::Value = serde_norway::from_str(text).ok()?;
    let keys: Vec<&str> = value
        .get("world")?
        .as_mapping()?
        .keys()
        .filter_map(serde_norway::Value::as_str)
        .collect();
    let named = |removed: &[&str]| -> Vec<String> {
        keys.iter()
            .filter(|key| removed.contains(key))
            .map(|key| format!("world.{key}"))
            .collect()
    };
    let words = |found: &[String]| match found.len() {
        1 => ("key", "it"),
        _ => ("keys", "them"),
    };
    let mut messages = Vec::new();
    let players = named(&REMOVED_WORLD_KEYS);
    if !players.is_empty() {
        let (noun, pronoun) = words(&players);
        messages.push(format!(
            "{}: removed {noun}: trvd builds every player itself, from the install's class and \
             skin files; delete {pronoun}. world.entry_content names the trv-world-entry/2 file \
            , world.starter_class the class a new \
             player starts in (knight when left out)",
            players.join(", ")
        ));
    }
    let stream = named(&REMOVED_STREAM_KEYS);
    if !stream.is_empty() {
        let (noun, pronoun) = words(&stream);
        messages.push(format!(
            "{}: removed {noun}: map streaming forgets a column that leaves world.map_stream_radius \
             and sends it again when it comes back, as the official server does; delete {pronoun}",
            stream.join(", ")
        ));
    }
    (!messages.is_empty()).then(|| messages.join("; "))
}

#[derive(Default)]
struct Issues(Vec<ConfigIssue>);

impl Issues {
    fn push(&mut self, key: impl Into<String>, message: impl Into<String>) {
        self.0.push(ConfigIssue {
            key: key.into(),
            message: message.into(),
        });
    }

    /// For each `(key, path, what)` of `paths` given but empty: it must name `what`, or be left
    /// out.
    fn empty_paths(&mut self, paths: &[(&str, &Option<PathBuf>, &str)]) {
        for (key, path, what) in paths {
            if path
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                self.push(*key, format!("must name {what}, or be left out"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "\
install:
  path: /srv/trv/Live
listen:
  as: [127.0.0.1:6560]
  world: [127.0.0.1]
  auth: [127.0.0.1:8791]
world:
  public_world_address: 127.0.0.1
  entry_content: /srv/trv/content/hub.world-shared.jsonl
";

    fn parse(text: &str) -> Result<Config, ConfigError> {
        Config::parse(text, "test.yaml")
    }

    fn issue_keys(text: &str) -> Vec<String> {
        parse(text)
            .unwrap_err()
            .issues()
            .iter()
            .map(|issue| issue.key.clone())
            .collect()
    }

    #[test]
    fn the_example_file_parses_and_validates() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/trvd.example.yaml"
        );
        let config = Config::load(path).unwrap();
        assert_eq!(config.world.port_base, 37001);
        assert_eq!(config.listen.as_addrs.len(), 2);
        assert_eq!(config.admin.group.as_deref(), Some("trvd-admin"));
        assert_eq!(config.logging.format, LogFormat::Text);
        assert_eq!(config.limits, LimitsConfig::default());
        assert_eq!(config.timeouts, TimeoutsConfig::default());
        assert!(config.relay.upstream_as.is_empty());
        assert_eq!(config.world.hub(), HubKind::Archive, "no private hub entry");
        assert_eq!(config.world.starter_class, "knight");
        assert!(config.admin.chat_accounts.is_empty(), "chat commands off");
        assert_eq!(config.world.spawn_templates, None);
        assert_eq!(config.world.base_stats, None);
        assert!(config.world.map_stream, "the hub goes on past its plaza");
        assert_eq!(config.world.map_stream_radius, 192);
        assert_eq!(config.world.map_columns, None);
        assert_eq!(config.world.map_beyond, MapBeyondKind::Generated);
        assert_eq!(config.world.map_seed, 0);
        assert_eq!(config.telemetry, TelemetryConfig::default(), "telemetry on");
        assert_eq!(
            config.telemetry_dir(),
            PathBuf::from("/var/lib/trvd/telemetry")
        );
        assert_eq!(config.network, NetworkConfig::default());
        assert_eq!(config.auth.mode, AuthMode::Libre);
    }

    /// Each configuration deploy/ ships lets players in: a login endpoint, an address for the
    /// launch kit and the key exchange the kit's `server.pem` starts. Only the VPS's address of
    /// the potato's is not listened on.
    #[test]
    fn the_shipped_files_let_players_log_in() {
        for (file, forwarded) in [("trvd.example.yaml", false), ("potato/trvd.yaml", true)] {
            let path = format!("{}/../../deploy/{file}", env!("CARGO_MANIFEST_DIR"));
            let config = Config::load(path).unwrap();
            assert!(!config.listen.auth.is_empty(), "{file}");
            crate::identity::kit::server_cfg(&config).unwrap();
            assert_eq!(config.auth.key_exchange, KeyExchangeMode::Require, "{file}");
            let warned: Vec<String> = (config.warnings().into_iter())
                .map(|issue| issue.key)
                .collect();
            let expected: &[&str] = if forwarded {
                &["world.public_world_address"]
            } else {
                &[]
            };
            assert_eq!(warned, expected, "{file}");
        }
    }

    #[test]
    fn defaults_fill_every_optional_key() {
        let config = parse(MINIMAL).unwrap();
        assert_eq!(config.store.db_path, PathBuf::from("/var/lib/trvd/trvd.db"));
        assert_eq!(config.admin.socket, PathBuf::from("/run/trvd/admin.sock"));
        assert_eq!(config.access.allowed_cidrs.len(), 2);
        assert!(
            config
                .access
                .allowed_cidrs
                .iter()
                .all(|net| net.addr().is_loopback())
        );
        assert_eq!(config.logging.level, "info");
        let (limits, timeouts) = config.runtime_limits();
        assert_eq!(limits.max_client_frame, 1 << 20);
        assert_eq!(timeouts.idle, None, "no client-silence limit by default");
        assert_eq!(timeouts.dead_peer, Duration::from_secs(60));
        assert_eq!(timeouts.keepalive, Duration::from_secs(30), "a quiet AS");
        assert_eq!(timeouts.mapdata_ping, crate::protocol::MAPDATA_PING_PERIOD);
        assert!(config.world.map_deflate, "map-data frames compressed");
        assert_eq!(config.network, NetworkConfig::default());
        let relaying = config.network.relaying();
        assert!(!relaying.lanes.per_think, "frames as they come");
        assert_eq!(
            relaying.velocity_deadband,
            Some(1.0),
            "the authority's rule"
        );
        assert_eq!(config.network.budget(), None);
        assert_eq!(config.world.content, ContentSource::Install);
        assert_eq!(config.world.starter_class, "knight", "the default starter");
        assert_eq!(config.world.spawn_templates, None, "no spawn templates");
        assert_eq!(config.world.base_stats, None, "trvd's own base stats");
        assert!(!config.world.map_stream, "no map streaming");
        assert_eq!(config.world.map_stream_radius, 192);
        assert_eq!(config.world.map_columns, None, "no captured columns");
        assert!(
            config.world.everdark && config.world.drowned && config.world.skylands,
            "the gem worlds served"
        );
    }

    #[test]
    fn refuses_unknown_keys() {
        let text = format!("{MINIMAL}timeouts:\n  idel: 5\n");
        let error = parse(&text).unwrap_err();
        let message = error.to_string();
        assert!(matches!(error, ConfigError::Parse { .. }), "{message}");
        assert!(message.contains("idel"), "{message}");
        assert!(message.contains("timeouts"), "{message}");

        let error = parse(&MINIMAL.replace("world:\n  public", "world:\n  prot_base: 1\n  public"))
            .unwrap_err();
        assert!(error.to_string().contains("prot_base"), "{error}");
    }

    #[test]
    fn wrong_types_name_the_key() {
        let error = parse(&MINIMAL.replace("[127.0.0.1:6560]", "[not-an-address]")).unwrap_err();
        assert!(error.to_string().contains("listen.as"), "{error}");
    }

    #[test]
    fn missing_required_keys_are_reported() {
        let error = parse("install:\n  path: /x\nlisten:\n  as: []\n  world: []\n").unwrap_err();
        assert!(error.to_string().contains("world"), "{error}");
    }

    /// Every value the checks refuse, each row with the keys `trvd check-config` names, in its
    /// order.
    #[test]
    fn refusals_name_keys_in_order() {
        let world = |keys: &str| MINIMAL.replace("world:\n", &format!("world:\n  {keys}\n"));
        let section = |name: &str, keys: &str| format!("{MINIMAL}{name}:\n  {keys}\n");
        let streaming = |keys: &str| world(&format!("map_stream: true\n  {keys}"));
        let semantic = "\
install:
  path: ''
listen:
  as: [127.0.0.1:37005, 127.0.0.1:37005, 127.0.0.1:0]
  world: []
world:
  port_base: 37001
  public_world_address: 0.0.0.0
  entry_content: /srv/e.jsonl
access:
  allowed_cidrs: []
logging:
  level: 'info,trvd=notalevel'
limits:
  connections_per_ip: 0
  max_client_frame: 4
  max_anomalies: 0
  pending_logins: 0
timeouts:
  login: 0
  keepalive: 60
  world_login: 0
admin:
  group: ''
";
        let rows: Vec<(String, &[&str])> = vec![
            (
                semantic.to_owned(),
                &[
                    "install.path",
                    "listen.as[1]",
                    "listen.as[2]",
                    "listen.world",
                    "listen.as[0]",
                    "listen.as[1]",
                    "world.public_world_address",
                    "admin.group",
                    "access.allowed_cidrs",
                    "logging.level",
                    "limits.connections_per_ip",
                    "limits.max_client_frame",
                    "limits.max_login_frame",
                    "limits.max_anomalies",
                    "limits.pending_logins",
                    "timeouts.login",
                    "timeouts.keepalive",
                    "timeouts.world_login",
                ],
            ),
            // The world ports start above the AS.
            (world("port_base: 6000"), &["listen.as[0]"]),
            (world("port_base: 0"), &["world.port_base"]),
            // Minutes that trvd's seconds would overflow.
            (
                world("lifetime: 307445734561825861\n  idle_stop: 5256001"),
                &["world.lifetime", "world.idle_stop"],
            ),
            // The login frame limit stays within the client frame limit.
            (
                section("limits", "max_login_frame: 8"),
                &["limits.max_login_frame"],
            ),
            (
                section("limits", "max_login_frame: 2097152"),
                &["limits.max_login_frame"],
            ),
            // The dead peer time must be set.
            (section("timeouts", "dead_peer: 0"), &["timeouts.dead_peer"]),
            (
                section("timeouts", "dead_peer: 86401"),
                &["timeouts.dead_peer"],
            ),
            (
                section("timeouts", "mapdata_ping_ms: 99"),
                &["timeouts.mapdata_ping_ms"],
            ),
            (
                section("timeouts", "mapdata_ping_ms: 60001"),
                &["timeouts.mapdata_ping_ms"],
            ),
            (
                section("admin", "chat_accounts: [2, 0, -4, 2]"),
                &[
                    "admin.chat_accounts[1]",
                    "admin.chat_accounts[2]",
                    "admin.chat_accounts[3]",
                ],
            ),
            (world("base_stats: ''"), &["world.base_stats"]),
            (world("dungeons: ''"), &["world.dungeons"]),
            (world("dungeon_archive: ''"), &["world.dungeon_archive"]),
            (world("tutorial: true"), &["world.tutorial"]),
            (
                world("tutorial: true\n  dungeon_archive: /srv/poi\n  new_account_start: false"),
                &["world.tutorial"],
            ),
            (world("live_events: [christmas]"), &["world.live_events"]),
            (
                MINIMAL.replace("/srv/trv/content/hub.world-shared.jsonl", "''"),
                &["world.entry_content"],
            ),
            (
                world("column_deflate_level: 0"),
                &["world.column_deflate_level"],
            ),
            (
                world("column_deflate_level: 10"),
                &["world.column_deflate_level"],
            ),
            (world("starter_class: wizard"), &["world.starter_class"]),
            (world("starter_class: Knight"), &["world.starter_class"]),
            (world("starter_class: ''"), &["world.starter_class"]),
            (
                streaming("map_stream_radius: 0"),
                &["world.map_stream_radius"],
            ),
            (
                streaming("map_stream_radius: 15"),
                &["world.map_stream_radius"],
            ),
            (
                streaming("map_stream_radius: 513"),
                &["world.map_stream_radius"],
            ),
            // Captured map columns need streaming, and a path.
            (
                world("map_columns: /srv/trv/content/s2-conn5.map-columns.jsonl"),
                &["world.map_columns"],
            ),
            (streaming("map_columns: ''"), &["world.map_columns"]),
        ];
        for (text, keys) in rows {
            assert_eq!(issue_keys(&text), keys, "{text}");
        }
    }

    #[test]
    fn public_address_takes_hosts() {
        assert!(check_public_address("10.0.1.12").is_ok());
        assert!(check_public_address("::1").is_ok());
        assert!(check_public_address("trv.example.invalid").is_ok());
        assert!(check_public_address("a-b.c").is_ok());
        for bad in [
            "",
            "0.0.0.0",
            "::",
            "224.0.0.1",
            "-bad.example",
            "a..b",
            "a b",
            "x:1",
        ] {
            assert!(check_public_address(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn warns_on_relay_and_ports() {
        let text = format!("{MINIMAL}relay:\n  upstream_as: [192.0.2.1:6560]\n").replace(
            "public_world_address: 127.0.0.1",
            "port_count: 4\n  badges: owned\n  public_world_address: 10.9.9.9",
        );
        let config = parse(&text).unwrap();
        let keys: Vec<String> = config.warnings().into_iter().map(|w| w.key).collect();
        assert_eq!(
            keys,
            [
                "world.port_count",
                "world.badges",
                "relay.upstream_as",
                "world.public_world_address"
            ]
        );
        assert!(parse(MINIMAL).unwrap().warnings().is_empty());
        // A host name, such as a hosts-mapped trovegame.com name (S4's fallback), works if every
        // player's machine resolves it to trvd.
        let named = MINIMAL.replace(
            "public_world_address: 127.0.0.1",
            "public_world_address: game.example.invalid",
        );
        let warnings = parse(&named).unwrap().warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("host name"), "{warnings:?}");
    }

    #[test]
    fn login_frame_limit_within_client() {
        let config = parse(MINIMAL).unwrap();
        assert_eq!(config.limits.max_login_frame, 256 * 1024);
        assert_eq!(config.runtime_limits().0.max_login_frame, 256 * 1024);
        let text =
            format!("{MINIMAL}limits:\n  max_client_frame: 65536\n  max_login_frame: 65536\n");
        assert!(parse(&text).is_ok());
    }

    #[test]
    fn idle_zero_disables_the_check() {
        let text = format!("{MINIMAL}timeouts:\n  idle: 0\n");
        let (_, timeouts) = parse(&text).unwrap().runtime_limits();
        assert_eq!(timeouts.idle, None);
        let text = format!("{MINIMAL}timeouts:\n  idle: 90\n  dead_peer: 15\n");
        let (_, timeouts) = parse(&text).unwrap().runtime_limits();
        assert_eq!(timeouts.idle, Some(Duration::from_secs(90)));
        assert_eq!(timeouts.dead_peer, Duration::from_secs(15));
    }

    #[test]
    fn map_ping_in_milliseconds() {
        let text = format!("{MINIMAL}timeouts:\n  mapdata_ping_ms: 15000\n");
        let (_, timeouts) = parse(&text).unwrap().runtime_limits();
        assert_eq!(timeouts.mapdata_ping, Duration::from_secs(15));
    }

    #[test]
    fn keepalive_below_idle_limit() {
        let text = format!(
            "{MINIMAL}network:\n  frame_per_think: true\n  velocity_deadband: 0\n  \
             outbox_latency_ms: 0\n  budget: {{mb: 5120, period: month}}\n"
        );
        let config = parse(&text).unwrap();
        let relaying = config.network.relaying();
        assert!(relaying.lanes.per_think);
        assert_eq!(
            (relaying.lanes.latency, relaying.velocity_deadband),
            (None, None)
        );
        let budget = config.network.budget().unwrap();
        assert_eq!(budget.bytes, 5120 << 20);
        assert_eq!(budget.period, crate::BudgetPeriod::Month);
        let text = format!(
            "{MINIMAL}network:\n  velocity_deadband: 9\n  outbox_latency_ms: 5\n  \
             budget: {{mb: 0}}\n"
        );
        assert_eq!(
            issue_keys(&text),
            [
                "network.velocity_deadband",
                "network.outbox_latency_ms",
                "network.budget.mb"
            ]
        );
        // The client's AS answers come only after keepalives.
        let text = format!("{MINIMAL}timeouts:\n  idle: 20\n");
        assert_eq!(issue_keys(&text), ["timeouts.keepalive"]);
    }

    #[test]
    fn chat_accounts_are_local_account_ids() {
        assert!(parse(MINIMAL).unwrap().admin.chat_accounts.is_empty());
        let text = format!("{MINIMAL}admin:\n  chat_accounts: [1, 3]\n");
        assert_eq!(parse(&text).unwrap().admin.chat_accounts, [1, 3]);
        // A label is not a local id.
        let text = format!("{MINIMAL}admin:\n  chat_accounts: [Admin]\n");
        assert!(matches!(parse(&text), Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn base_stats_name_a_file() {
        let text = MINIMAL.replace(
            "world:\n",
            "world:\n  base_stats: /srv/trv/content/s1.base-stats.jsonl\n",
        );
        assert_eq!(
            parse(&text).unwrap().world.base_stats,
            Some(PathBuf::from("/srv/trv/content/s1.base-stats.jsonl"))
        );
    }

    #[test]
    fn dungeons_name_a_folder() {
        assert_eq!(parse(MINIMAL).unwrap().world.dungeons, None);
        let text = MINIMAL.replace("world:\n", "world:\n  dungeons: /srv/trv/dungeons\n");
        assert_eq!(
            parse(&text).unwrap().world.dungeons,
            Some(PathBuf::from("/srv/trv/dungeons"))
        );
        let text = MINIMAL.replace("world:\n", "world:\n  live_events: [snowfest]\n");
        assert_eq!(parse(&text).unwrap().world.live_events, ["snowfest"]);
    }

    #[test]
    fn old_product_books_key_warns() {
        // Older configs name both retired files: such a config still loads, the keys only
        // warned of, whatever they name.
        for path in ["/srv/trv/content/s1.product-books.jsonl", "''"] {
            let text = MINIMAL.replace(
                "world:\n",
                &format!(
                    "world:\n  product_books: {path}\n  spawn_templates: /srv/trv/s1.spawn-templates.jsonl\n"
                ),
            );
            let config = parse(&text).unwrap();
            let keys: Vec<String> = config.warnings().into_iter().map(|w| w.key).collect();
            assert_eq!(
                keys,
                ["world.spawn_templates", "world.product_books"],
                "{path}"
            );
        }
        assert!(parse(MINIMAL).unwrap().warnings().is_empty());
    }

    #[test]
    fn world_content_names_its_source() {
        // The placeholder passes here: that it builds no player is startup's to say.
        let text = MINIMAL.replace("world:\n", "world:\n  content: placeholder\n");
        assert_eq!(
            parse(&text).unwrap().world.content,
            ContentSource::Placeholder
        );
        let text = MINIMAL.replace("world:\n", "world:\n  content: archives\n");
        assert!(matches!(parse(&text), Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn entry_content_names_file() {
        const ENTRY: &str = "/srv/trv/content/hub.world-shared.jsonl";
        let world = parse(MINIMAL).unwrap().world;
        assert_eq!(world.entry_content, Some(PathBuf::from(ENTRY)));
        assert_eq!(world.hub(), HubKind::Captured);
        // Without an entry the hub is the archive's, which needs the archive and generated ground.
        let bare = MINIMAL.replace(&format!("  entry_content: {ENTRY}\n"), "");
        assert_eq!(issue_keys(&bare), ["world.dungeon_archive"]);
        let archive = format!("{bare}  dungeon_archive: /srv/poi\n");
        let world = parse(&archive).unwrap().world;
        assert_eq!(
            (world.hub(), world.hub_season.as_str()),
            (HubKind::Archive, "auto")
        );
        assert_eq!(
            issue_keys(&format!("{archive}  map_beyond: captured\n")),
            ["world.map_beyond"]
        );
        assert_eq!(
            issue_keys(&format!("{archive}  hub_season: ../winter\n")),
            ["world.hub_season"]
        );
        let pinned = format!("{archive}  hub_season: 2020_winter\n");
        assert_eq!(parse(&pinned).unwrap().world.hub_season, "2020_winter");
        assert_eq!(
            issue_keys(&format!("{bare}  hub: captured\n")),
            ["world.entry_content"]
        );
        let both = format!("{MINIMAL}  hub: archive\n  dungeon_archive: /srv/poi\n");
        assert_eq!(parse(&both).unwrap().world.hub(), HubKind::Archive);
        // Beyond loopback too: nothing of a captured profile reaches a player.
        for (from, to) in [
            ("as: [127.0.0.1:6560]", "as: [10.0.1.12:6560]"),
            ("world: [127.0.0.1]", "world: [127.0.0.1, 0.0.0.0]"),
        ] {
            let config = parse(&MINIMAL.replace(from, to)).unwrap();
            let listen = &config.listen;
            assert!(
                listen.as_addrs.iter().any(|addr| !addr.ip().is_loopback())
                    || listen.world.iter().any(|ip| !ip.is_loopback()),
                "{to}"
            );
        }
    }

    #[test]
    fn starter_class_is_file_stem() {
        assert_eq!(parse(MINIMAL).unwrap().world.starter_class, "knight");
        let bard = format!("{MINIMAL}  starter_class: bard\n");
        assert_eq!(parse(&bard).unwrap().world.starter_class, "bard");
    }

    #[test]
    fn refuses_removed_player_keys() {
        // The built players' file of before trvd built every player itself: the one key named.
        let built = format!("{MINIMAL}  player: built\n  starter_class: bard\n");
        let error = parse(&built).unwrap_err();
        assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
        let message = error.to_string();
        assert!(
            message.starts_with("test.yaml: world.player: removed key: "),
            "{message}"
        );
        assert!(message.contains("delete it."), "{message}");
        // The generic profile's: every one, in file order.
        let generic = MINIMAL.replace(
            "world:\n",
            "world:\n  class_templates: /srv/c.jsonl\n  profile_template: /srv/t.jsonl\n  \
             component_stubs: /srv/s.jsonl\n",
        );
        let message = parse(&generic).unwrap_err().to_string();
        assert!(
            message.starts_with(
                "test.yaml: world.class_templates, world.profile_template, \
                 world.component_stubs: removed keys: "
            ),
            "{message}"
        );
        assert!(message.contains("delete them."), "{message}");
        // In another section the name is an unknown key like any other.
        let elsewhere = format!("{MINIMAL}store:\n  player: built\n");
        let message = parse(&elsewhere).unwrap_err().to_string();
        assert!(
            message.contains("player") && !message.contains("removed"),
            "{message}"
        );
    }

    #[test]
    fn map_streaming_needs_a_sane_radius() {
        let on = MINIMAL.replace("world:\n", "world:\n  map_stream: true\n");
        let config = parse(&on).unwrap();
        assert!(config.world.map_stream);
        assert_eq!(config.world.map_stream_radius, 192);
        assert!(config.warnings().is_empty());
        // The unloading of before the official circle is refused by name, with what replaced it.
        let text = on.replace(
            "map_stream: true\n",
            "map_stream: true\n  map_unload: false\n",
        );
        let message = parse(&text).unwrap_err().to_string();
        assert!(
            message.starts_with("test.yaml: world.map_unload: removed key: "),
            "{message}"
        );
        assert!(message.contains("forgets a column"), "{message}");
    }

    #[test]
    fn captured_map_columns_need_streaming() {
        let columns = "  map_columns: /srv/trv/content/s2-conn5.map-columns.jsonl\n";
        let on = MINIMAL.replace(
            "world:\n",
            &format!("world:\n  map_stream: true\n{columns}"),
        );
        let config = parse(&on).unwrap();
        assert_eq!(
            config.world.map_columns.as_deref(),
            Some(Path::new("/srv/trv/content/s2-conn5.map-columns.jsonl"))
        );
        assert!(config.warnings().is_empty());
    }

    #[test]
    fn player_death_on_by_default() {
        assert_eq!(
            parse(MINIMAL).unwrap().world.player_death,
            PlayerDeath::Experimental
        );
        let with = |keys: &str| MINIMAL.replace("world:\n", &format!("world:\n{keys}"));
        assert_eq!(
            parse(&with("  player_death: off\n"))
                .unwrap()
                .world
                .player_death,
            PlayerDeath::Off
        );
        assert_eq!(
            parse(&with("  player_death: experimental\n"))
                .unwrap()
                .world
                .player_death,
            PlayerDeath::Experimental
        );
        for bad in ["  player_death: on\n", "  player_death: true\n"] {
            let error = parse(&with(bad)).unwrap_err();
            assert!(
                matches!(error, ConfigError::Parse { .. }),
                "{bad:?}: {error}"
            );
        }
    }

    #[test]
    fn outer_ground_generated_by_default() {
        use crate::world::columns::MapBeyond;
        use libretrv_world::GenSettings;

        // By default: generated, seed 0.
        let config = parse(MINIMAL).unwrap();
        assert_eq!(config.world.map_beyond, MapBeyondKind::Generated);
        assert_eq!(config.world.map_seed, 0);
        assert_eq!(
            config.world.beyond(),
            MapBeyond::Generated(GenSettings { seed: 0 })
        );
        let with = |keys: &str| MINIMAL.replace("world:\n", &format!("world:\n{keys}"));
        let seeded = parse(&with(
            "  map_beyond: generated\n  map_seed: 18446744073709551615\n",
        ))
        .unwrap();
        assert_eq!(
            seeded.world.beyond(),
            MapBeyond::Generated(GenSettings { seed: u64::MAX })
        );
        assert!(seeded.warnings().is_empty());
        // Captured: the ordinary path; a seed then does nothing, which the warnings say.
        let captured = parse(&with("  map_beyond: captured\n")).unwrap();
        assert_eq!(captured.world.beyond(), MapBeyond::Captured);
        assert!(captured.warnings().is_empty());
        let both = parse(&with("  map_beyond: captured\n  map_seed: 7\n")).unwrap();
        let warnings: Vec<String> = both.warnings().iter().map(|w| w.key.clone()).collect();
        assert_eq!(warnings, ["world.map_seed"]);
        // Anything else is refused by name, a negative seed too.
        for bad in [
            "  map_beyond: flat\n",
            "  map_beyond: true\n",
            "  map_seed: -1\n",
            "  map_seed: lots\n",
        ] {
            let error = parse(&with(bad)).unwrap_err();
            assert!(
                matches!(error, ConfigError::Parse { .. }),
                "{bad:?}: {error}"
            );
            let key = if bad.contains("seed") {
                "map_seed"
            } else {
                "map_beyond"
            };
            assert!(error.to_string().contains(key), "{bad:?}: {error}");
        }
    }
}
