//! `troved.yaml`: the keys of `deploy/troved.example.yaml`, deserialized with unknown keys
//! refused, then validated with every problem reported by its key path.
//!
//! Sections `install`, `listen` and `world` are required, and so are `install.path`, both
//! `listen` lists and `world.public_world_address`; every other key has the default the example
//! file shows. `limits` and `timeouts` are troved's own tunables (connection safety, keepalive
//! cadence, dead-peer detection), also documented in the example file.

use std::collections::HashSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use serde::Deserialize;

pub use crate::world::tables::ContentSource;

/// Default location of the configuration file.
pub const DEFAULT_CONFIG_PATH: &str = "/etc/troved/troved.yaml";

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
    /// The admin socket used by trovectl.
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
    /// Redacted golden sessions (used by the replay tooling, not by troved itself).
    #[serde(default)]
    pub golden: GoldenConfig,
    /// Connection-safety limits.
    #[serde(default)]
    pub limits: LimitsConfig,
    /// Timeouts and the keepalive cadence, in seconds.
    #[serde(default)]
    pub timeouts: TimeoutsConfig,
}

/// `world.player`: how each player's own entity is made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerSource {
    /// Rendered from `world.profile_template` (or the entry file's own entity without one).
    #[default]
    Template,
    /// Built by troved ([`crate::world::content::PlayerBuilder`]).
    Built,
}

impl std::fmt::Display for PlayerSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Template => "template",
            Self::Built => "built",
        })
    }
}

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
}

/// `world`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    /// First world port; instance `n` (in world-id order, from 0) listens on `port_base + n`.
    #[serde(default = "default_port_base")]
    pub port_base: u16,
    /// Number of world ports, and so the most world instances.
    #[serde(default = "default_port_count")]
    pub port_count: u16,
    /// Address (IP literal or host name) put in the world assignment sent to clients.
    pub public_world_address: String,
    /// Where the block palette and the class table come from.
    #[serde(default)]
    pub content: ContentSource,
    /// A world-entry content file written by `trovecap world-entry`, replayed to every player
    /// entering a world ([`crate::world::content::CapturedEntryContent`]); absent (the default),
    /// troved sends its minimal entry ([`crate::MinimalEntryContent`]).
    #[serde(default)]
    pub entry_content: Option<PathBuf>,
    /// A profile template written by `trovecap profile-template`
    /// ([`crate::world::content::ProfileTemplate`]): every player's own entity is rendered from
    /// it, and `entry_content` must then name the `troveps-world-entry/2` file written with it
    /// ([`crate::world::content::AssembledEntryContent`]). It makes classes owned: a new player
    /// owns the template's starter class. Absent (the default), `entry_content` is sent as it is.
    #[serde(default)]
    pub profile_template: Option<PathBuf>,
    /// How each player's own entity is made: `template` (the default) renders it from
    /// `profile_template`; `built` builds it from the game's data and troved's records
    /// ([`crate::world::content::PlayerBuilder`], PLAN.md milestone A), with no captured profile.
    /// `built` needs `entry_content` (the `troveps-world-entry/2` file) and no `profile_template`.
    #[serde(default)]
    pub player: PlayerSource,
    /// The class a new player owns and starts in when `player` is `built`: a class file stem
    /// (`knight`, `gunslinger`, ...). Absent, `knight`.
    #[serde(default)]
    pub starter_class: Option<String>,
    /// A component stub file written by `trovecap entity-census`
    /// ([`crate::world::content::ComponentStubs`]): the bodies strangers' entities carried, which
    /// the other players' view of each player takes for the private components
    /// ([`crate::world::content::OtherView`]). Needs `profile_template`. Absent (the default),
    /// the others' view holds the template's form of every component.
    #[serde(default)]
    pub component_stubs: Option<PathBuf>,
    /// A spawn template file written by `trovecap spawn-templates`, the mob births an admin's
    /// `!spawn` copies ([`crate::SpawnTemplates`]); absent (the default), `!spawn` answers that no
    /// templates are loaded.
    #[serde(default)]
    pub spawn_templates: Option<PathBuf>,
    /// A product-book file written by `trovecap product-books`: the store's class page at 0
    /// credits, and what buying a class grants ([`crate::world::content::ProductBooks`]); absent
    /// (the default), product lists get an empty book and purchases no answer.
    #[serde(default)]
    pub product_books: Option<PathBuf>,
    /// A class-template file written by `trovecap class-templates`: the ability bar a class switch
    /// sends ([`crate::world::content::ClassTemplates`]); absent (the default), a switch gets the
    /// class-switch reply alone.
    #[serde(default)]
    pub class_templates: Option<PathBuf>,
    /// Streams the hub's map columns past the entry's as players walk, flat ground beyond them
    /// ([`crate::world::columns`]); needs `entry_content`. Off by default.
    #[serde(default)]
    pub map_stream: bool,
    /// How far around a player columns are streamed, in blocks (Chebyshev); 16 to 512, 192 by
    /// default (about what the official hub streamed).
    #[serde(default = "default_map_stream_radius")]
    pub map_stream_radius: u32,
    /// Whether columns far behind a player are unloaded (`MAPDATA_COLUMN_NOTICE`), past the
    /// radius plus 128 blocks. Off by default: the official rule is not known yet.
    #[serde(default)]
    pub map_unload: bool,
    /// A map-column file written by `trovecap map-columns`: the official columns a capture's walk
    /// around the hub received ([`crate::world::columns::CapturedColumns`]). Streaming sends them
    /// where the file has a column, the flat column only where it has none, and the hub's terrain
    /// takes their cells. Needs `entry_content` and `map_stream: true`. Absent (the default),
    /// every column past the entry's is the flat one.
    #[serde(default)]
    pub map_columns: Option<PathBuf>,
}

/// `store`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreConfig {
    /// SQLite database file.
    #[serde(default = "default_db_path")]
    pub db_path: PathBuf,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            db_path: default_db_path(),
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
    /// Group that may use the socket (`null` for none: root and troved's user only).
    #[serde(default = "default_admin_group")]
    pub group: Option<String>,
    /// Local account ids (as `trovectl account list` shows them) whose chat lines starting with
    /// `!` are admin commands (`!help` lists them); empty, the default, turns chat commands off.
    #[serde(default)]
    pub chat_accounts: Vec<i64>,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            socket: default_admin_socket(),
            group: default_admin_group(),
            chat_accounts: Vec::new(),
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

/// `golden`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenConfig {
    /// Directory of redacted golden sessions.
    #[serde(default = "default_golden_dir")]
    pub dir: PathBuf,
}

impl Default for GoldenConfig {
    fn default() -> Self {
        Self {
            dir: default_golden_dir(),
        }
    }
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
    /// Refused logins of unknown accounts kept in memory for `trovectl account pending`.
    #[serde(default = "default_pending_logins")]
    pub pending_logins: u32,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            connections_per_ip: default_connections_per_ip(),
            max_client_frame: default_max_client_frame(),
            max_login_frame: default_max_login_frame(),
            max_anomalies: default_max_anomalies(),
            pending_logins: default_pending_logins(),
        }
    }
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
    /// How long data troved sent may stay unacknowledged by the peer's TCP stack before the
    /// connection counts as dead (`TCP_USER_TIMEOUT`, and the `SO_KEEPALIVE` probe timing).
    #[serde(default = "default_dead_peer")]
    pub dead_peer: u64,
    /// Interval of the NET_KEEPALIVE messages troved sends on the AS connection, the only one
    /// they travel on.
    #[serde(default = "default_keepalive")]
    pub keepalive: u64,
    /// How long a world assignment waits for the client's world connection.
    #[serde(default = "default_world_login_timeout")]
    pub world_login: u64,
}

impl Default for TimeoutsConfig {
    fn default() -> Self {
        Self {
            login: default_login_timeout(),
            idle: default_idle_timeout(),
            dead_peer: default_dead_peer(),
            keepalive: default_keepalive(),
            world_login: default_world_login_timeout(),
        }
    }
}

fn default_port_base() -> u16 {
    37001
}

fn default_port_count() -> u16 {
    99
}

fn default_map_stream_radius() -> u32 {
    crate::world::columns::STREAM_RADIUS
}

fn default_db_path() -> PathBuf {
    PathBuf::from("/var/lib/troved/troved.db")
}

fn default_admin_socket() -> PathBuf {
    PathBuf::from(trove_admin::DEFAULT_SOCKET_PATH)
}

#[allow(clippy::unnecessary_wraps)] // serde needs the field's type
fn default_admin_group() -> Option<String> {
    Some("troved-admin".to_owned())
}

/// Loopback only: nobody else can connect until the configuration says so.
fn default_allowed_cidrs() -> Vec<IpNet> {
    vec![
        IpNet::V4(Ipv4Net::new_assert(Ipv4Addr::LOCALHOST, 8)),
        IpNet::V6(Ipv6Net::new_assert(Ipv6Addr::LOCALHOST, 128)),
    ]
}

fn default_profiles_dir() -> PathBuf {
    PathBuf::from("/usr/local/share/troveps/protocol/profiles")
}

fn default_schemas_dir() -> PathBuf {
    PathBuf::from("/usr/local/share/troveps/protocol/schemas")
}

fn default_secrets_dir() -> PathBuf {
    PathBuf::from("/etc/troved/secrets")
}

fn default_log_level() -> String {
    "info".to_owned()
}

fn default_golden_dir() -> PathBuf {
    PathBuf::from("/var/lib/troved/golden")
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

fn default_login_timeout() -> u64 {
    30
}

/// No client-silence limit: the real client is never silent for long (S1,
/// docs/research/s1-capture-results.md section 4.4), and a limit would only add a way to lose it.
/// Dead peers are found by `dead_peer` instead.
fn default_idle_timeout() -> u64 {
    0
}

/// P1 treats 60 s without data as a lost connection (section 4.9); a peer whose TCP stack has
/// acknowledged nothing troved sent for as long is gone.
fn default_dead_peer() -> u64 {
    60
}

/// The official AS sends a keepalive every 2.0 s and the client answers each with a ping (S1,
/// docs/research/s1-capture-results.md section 4.2).
fn default_keepalive() -> u64 {
    2
}

fn default_world_login_timeout() -> u64 {
    60
}

/// Highest accepted `limits.pending_logins`.
const MAX_PENDING_LOGINS: u32 = 1024;

/// The client gives up on a connection that stays silent this long (P1 treats 60 s without data
/// as a lost connection, docs/research/p1-message-layer.md section 4.9), so troved's keepalive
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
    /// required key). The message names the key path where the parser knows it.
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
    ///
    /// # Errors
    ///
    /// [`ConfigError`] naming the file and, for parse and validation problems, the key path.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text, path)
    }

    /// Parses and validates configuration text; `origin` names it in errors.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Parse`] or [`ConfigError::Invalid`].
    pub fn parse(text: &str, origin: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let origin = origin.as_ref();
        let config: Self = serde_norway::from_str(text).map_err(|error| ConfigError::Parse {
            path: origin.to_owned(),
            message: error.to_string(),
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
        issues.0
    }

    /// The listen addresses (`listen.as` and `listen.world`) that are not on loopback, as text.
    #[must_use]
    pub fn non_loopback_listen(&self) -> Vec<String> {
        self.listen
            .as_addrs
            .iter()
            .map(SocketAddr::ip)
            .chain(self.listen.world.iter().copied())
            .filter(|ip| !ip.is_loopback())
            .map(|ip| ip.to_string())
            .collect()
    }

    /// Non-fatal observations worth logging at startup and printing in `check-config`.
    #[must_use]
    pub fn warnings(&self) -> Vec<ConfigIssue> {
        let mut warnings = Issues::default();
        if !self.relay.upstream_as.is_empty() {
            warnings.push(
                "relay.upstream_as",
                "this build has no import relay; the list is ignored",
            );
        }
        let address = &self.world.public_world_address;
        if address.parse::<IpAddr>().is_err() {
            warnings.push(
                "world.public_world_address",
                format!(
                    "{address} is a host name: the client resolves it itself, so it must resolve \
                     to this server on every player's machine (a hosts entry, dns/)"
                ),
            );
        }
        if let Ok(ip) = self.world.public_world_address.parse::<IpAddr>() {
            let listened = self
                .listen
                .world
                .iter()
                .any(|listen| *listen == ip || listen.is_unspecified());
            if !listened {
                warnings.push(
                    "world.public_world_address",
                    format!(
                        "{ip} is not among listen.world; clients are sent to an address troved does \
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
        }
        if self.world.map_unload && !self.world.map_stream {
            warnings.push("world.map_unload", "has no effect without world.map_stream");
        }
        warnings.0
    }

    /// The `limits` and `timeouts` sections as the server uses them.
    #[must_use]
    pub fn runtime_limits(&self) -> (crate::Limits, crate::Timeouts) {
        let limits = crate::Limits {
            connections_per_ip: self.limits.connections_per_ip,
            max_client_frame: self.limits.max_client_frame,
            max_login_frame: self.limits.max_login_frame,
            max_anomalies: self.limits.max_anomalies,
            pending_logins: usize::try_from(self.limits.pending_logins).unwrap_or(usize::MAX),
        };
        let timeouts = crate::Timeouts {
            login: Duration::from_secs(self.timeouts.login),
            idle: (self.timeouts.idle > 0).then(|| Duration::from_secs(self.timeouts.idle)),
            dead_peer: Duration::from_secs(self.timeouts.dead_peer),
            keepalive: Duration::from_secs(self.timeouts.keepalive),
            world_login: Duration::from_secs(self.timeouts.world_login),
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
        if world.port_count == 0 {
            issues.push(
                "world.port_count",
                "must be at least 1 (the hub needs a port)",
            );
        }
        let last = u32::from(world.port_base) + u32::from(world.port_count);
        if world.port_count > 0 && last - 1 > u32::from(u16::MAX) {
            issues.push(
                "world.port_count",
                format!(
                    "world.port_base {} plus {} ports runs past port 65535",
                    world.port_base, world.port_count
                ),
            );
        }
        let range = u32::from(world.port_base)..last;
        for (index, addr) in self.listen.as_addrs.iter().enumerate() {
            if range.contains(&u32::from(addr.port())) {
                issues.push(
                    format!("listen.as[{index}]"),
                    format!(
                        "port {} lies in the world port range {}-{}",
                        addr.port(),
                        world.port_base,
                        last.saturating_sub(1)
                    ),
                );
            }
        }
        if let Err(message) = check_public_address(&world.public_world_address) {
            issues.push("world.public_world_address", message);
        }
        if world
            .entry_content
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            issues.push(
                "world.entry_content",
                "must name a file written by trovecap world-entry, or be left out",
            );
        }
        if world
            .spawn_templates
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            issues.push(
                "world.spawn_templates",
                "must name a file written by trovecap spawn-templates, or be left out",
            );
        }
        for (key, path, tool) in [
            (
                "world.product_books",
                &world.product_books,
                "trovecap product-books",
            ),
            (
                "world.class_templates",
                &world.class_templates,
                "trovecap class-templates",
            ),
        ] {
            if path
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                issues.push(
                    key,
                    format!("must name a file written by {tool}, or be left out"),
                );
            }
        }
        if world
            .profile_template
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            issues.push(
                "world.profile_template",
                "must name a file written by trovecap profile-template, or be left out",
            );
        }
        if world.profile_template.is_some() && world.entry_content.is_none() {
            issues.push(
                "world.profile_template",
                "needs world.entry_content: the template completes the troveps-world-entry/2 file \
                 trovecap profile-template wrote beside it",
            );
        }
        if world
            .component_stubs
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            issues.push(
                "world.component_stubs",
                "must name a file written by trovecap entity-census, or be left out",
            );
        } else if world.component_stubs.is_some() && world.profile_template.is_none() {
            issues.push(
                "world.component_stubs",
                "needs world.profile_template: the stubs cut the generic profile's private \
                 components for the other players",
            );
        }
        if world.player == PlayerSource::Built {
            if world.entry_content.is_none() {
                issues.push(
                    "world.player",
                    "built needs world.entry_content: the troveps-world-entry/2 file gives the \
                     world, troved builds the player",
                );
            }
            if world.profile_template.is_some() {
                issues.push(
                    "world.profile_template",
                    "must be left out with world.player: built, which builds every player \
                     instead of rendering the template",
                );
            }
            if world.component_stubs.is_some() {
                issues.push(
                    "world.component_stubs",
                    "must be left out with world.player: built",
                );
            }
            if world.content == ContentSource::Placeholder {
                issues.push(
                    "world.player",
                    "built needs world.content: install, for the class and skin files",
                );
            }
        }
        if let Some(stem) = &world.starter_class {
            if world.player != PlayerSource::Built {
                issues.push(
                    "world.starter_class",
                    "only applies with world.player: built (a template's starter class is its own)",
                );
            } else if !crate::world::classes::CLASS_NUMBERS
                .iter()
                .any(|(_, known)| known == stem)
            {
                issues.push(
                    "world.starter_class",
                    format!("{stem:?} is not a class file stem (knight, gunslinger, ...)"),
                );
            }
        }
        if world.map_stream && world.entry_content.is_none() {
            issues.push(
                "world.map_stream",
                "needs world.entry_content: streaming starts from the captured entry's map columns",
            );
        }
        if world
            .map_columns
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            issues.push(
                "world.map_columns",
                "must name a file written by trovecap map-columns, or be left out",
            );
        } else if world.map_columns.is_some() {
            if !world.map_stream {
                issues.push(
                    "world.map_columns",
                    "needs world.map_stream: true: the captured columns are streamed past the \
                     entry's",
                );
            }
            if world.entry_content.is_none() {
                issues.push(
                    "world.map_columns",
                    "needs world.entry_content: the entry's own columns and its ground level come \
                     from it",
                );
            }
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
        // Without a template, every player who enters gets the file's profile as their own: it is
        // for a test by the capture's owner, on this host. With one, the entry file must be the
        // shared one and the template scrubbed, which only loading them shows
        // (crate::startup::check_entry_exposure).
        let open = self.non_loopback_listen();
        if world.entry_content.is_some()
            && world.profile_template.is_none()
            && world.player == PlayerSource::Template
            && !open.is_empty()
        {
            issues.push(
                "world.entry_content",
                format!(
                    "needs every listen address on loopback (not {}): the file holds its owner's \
                     profile, which every player who enters gets",
                    open.join(", ")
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
        let mut seen = HashSet::new();
        for (index, id) in self.admin.chat_accounts.iter().enumerate() {
            let key = format!("admin.chat_accounts[{index}]");
            if *id < 1 {
                issues.push(
                    key,
                    "must be a local account id, 1 or more (`trovectl account list`, column ID)",
                );
            } else if !seen.insert(*id) {
                issues.push(key, format!("account {id} is listed twice"));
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
                format!("not a tracing filter ({error}); e.g. info or info,troved=debug"),
            );
        }
    }

    fn check_limits(&self, issues: &mut Issues) {
        let limits = &self.limits;
        if limits.connections_per_ip == 0 {
            issues.push("limits.connections_per_ip", "must be at least 1");
        }
        if !(16..=trove_frame::MAX_BODY_LEN).contains(&limits.max_client_frame) {
            issues.push(
                "limits.max_client_frame",
                format!("must be 16 to {} bytes", trove_frame::MAX_BODY_LEN),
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
        if timeouts.world_login == 0 {
            issues.push("timeouts.world_login", "must be at least 1 second");
        }
        if timeouts.dead_peer == 0 {
            issues.push(
                "timeouts.dead_peer",
                "must be at least 1 second: it is how dead peers are found",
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

#[derive(Default)]
struct Issues(Vec<ConfigIssue>);

impl Issues {
    fn push(&mut self, key: impl Into<String>, message: impl Into<String>) {
        self.0.push(ConfigIssue {
            key: key.into(),
            message: message.into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "\
install:
  path: /srv/trove/Live
listen:
  as: [127.0.0.1:6560]
  world: [127.0.0.1]
world:
  public_world_address: 127.0.0.1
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
            "/../../deploy/troved.example.yaml"
        );
        let config = Config::load(path).unwrap();
        assert_eq!(config.world.port_base, 37001);
        assert_eq!(config.world.port_count, 99);
        assert_eq!(config.listen.as_addrs.len(), 2);
        assert_eq!(config.admin.group.as_deref(), Some("troved-admin"));
        assert_eq!(config.logging.format, LogFormat::Text);
        assert_eq!(config.limits, LimitsConfig::default());
        assert_eq!(config.timeouts, TimeoutsConfig::default());
        assert!(config.relay.upstream_as.is_empty());
        assert_eq!(config.world.entry_content, None);
        assert!(config.admin.chat_accounts.is_empty(), "chat commands off");
        assert_eq!(config.world.spawn_templates, None);
        assert!(!config.world.map_stream, "map streaming off");
        assert_eq!(config.world.map_stream_radius, 192);
        assert!(!config.world.map_unload);
        assert_eq!(config.world.map_columns, None);
    }

    #[test]
    fn defaults_fill_every_optional_key() {
        let config = parse(MINIMAL).unwrap();
        assert_eq!(
            config.store.db_path,
            PathBuf::from("/var/lib/troved/troved.db")
        );
        assert_eq!(config.admin.socket, PathBuf::from("/run/troved/admin.sock"));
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
        assert_eq!(timeouts.keepalive, Duration::from_secs(2));
        assert_eq!(config.world.content, ContentSource::Install);
        assert_eq!(config.world.entry_content, None, "the minimal entry");
        assert_eq!(config.world.spawn_templates, None, "no spawn templates");
        assert!(!config.world.map_stream, "no map streaming");
        assert_eq!(config.world.map_stream_radius, 192);
        assert!(!config.world.map_unload, "no unloading");
        assert_eq!(config.world.map_columns, None, "no captured columns");
    }

    #[test]
    fn unknown_keys_are_refused_with_their_path() {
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

    #[test]
    fn semantic_problems_name_their_keys() {
        let text = "\
install:
  path: ''
listen:
  as: [127.0.0.1:37005, 127.0.0.1:37005, 127.0.0.1:0]
  world: []
world:
  port_base: 37001
  port_count: 99
  public_world_address: 0.0.0.0
access:
  allowed_cidrs: []
logging:
  level: 'info,troved=notalevel'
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
        let keys = issue_keys(text);
        for key in [
            "install.path",
            "listen.as[1]",
            "listen.as[2]",
            "listen.world",
            "listen.as[0]",
            "world.public_world_address",
            "access.allowed_cidrs",
            "logging.level",
            "limits.connections_per_ip",
            "limits.max_client_frame",
            "limits.max_anomalies",
            "limits.pending_logins",
            "timeouts.login",
            "timeouts.keepalive",
            "timeouts.world_login",
            "admin.group",
        ] {
            assert!(
                keys.iter().any(|k| k == key),
                "{key} not reported: {keys:?}"
            );
        }
    }

    #[test]
    fn world_port_range_must_fit() {
        let text = MINIMAL.replace("world:\n", "world:\n  port_base: 65500\n  port_count: 99\n");
        assert!(issue_keys(&text).contains(&"world.port_count".to_owned()));
        let text = MINIMAL.replace("world:\n", "world:\n  port_base: 0\n");
        assert!(issue_keys(&text).contains(&"world.port_base".to_owned()));
    }

    #[test]
    fn public_address_accepts_ips_and_host_names() {
        assert!(check_public_address("10.0.1.12").is_ok());
        assert!(check_public_address("::1").is_ok());
        assert!(check_public_address("troveps.example.invalid").is_ok());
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
    fn warnings_cover_the_relay_and_the_public_address() {
        let text = format!("{MINIMAL}relay:\n  upstream_as: [192.0.2.1:6560]\n").replace(
            "public_world_address: 127.0.0.1",
            "public_world_address: 10.9.9.9",
        );
        let config = parse(&text).unwrap();
        let keys: Vec<String> = config.warnings().into_iter().map(|w| w.key).collect();
        assert_eq!(keys, ["relay.upstream_as", "world.public_world_address"]);
        assert!(parse(MINIMAL).unwrap().warnings().is_empty());
        // A host name, such as a hosts-mapped trovegame.com name (S4's fallback), works if every
        // player's machine resolves it to troved.
        let named = MINIMAL.replace(
            "public_world_address: 127.0.0.1",
            "public_world_address: game.example.invalid",
        );
        let warnings = parse(&named).unwrap().warnings();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("host name"), "{warnings:?}");
    }

    #[test]
    fn the_login_frame_limit_stays_within_the_client_frame_limit() {
        let config = parse(MINIMAL).unwrap();
        assert_eq!(config.limits.max_login_frame, 256 * 1024);
        assert_eq!(config.runtime_limits().0.max_login_frame, 256 * 1024);
        for bad in ["max_login_frame: 8", "max_login_frame: 2097152"] {
            let text = format!("{MINIMAL}limits:\n  {bad}\n");
            assert!(
                issue_keys(&text).contains(&"limits.max_login_frame".to_owned()),
                "{bad}"
            );
        }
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
    fn the_dead_peer_time_must_be_set() {
        for bad in ["dead_peer: 0", "dead_peer: 86401"] {
            let text = format!("{MINIMAL}timeouts:\n  {bad}\n");
            assert!(
                issue_keys(&text).contains(&"timeouts.dead_peer".to_owned()),
                "{bad}"
            );
        }
    }

    #[test]
    fn chat_accounts_are_local_account_ids() {
        assert!(parse(MINIMAL).unwrap().admin.chat_accounts.is_empty());
        let text = format!("{MINIMAL}admin:\n  chat_accounts: [1, 3]\n");
        assert_eq!(parse(&text).unwrap().admin.chat_accounts, [1, 3]);
        let text = format!("{MINIMAL}admin:\n  chat_accounts: [2, 0, -4, 2]\n");
        assert_eq!(
            issue_keys(&text),
            [
                "admin.chat_accounts[1]",
                "admin.chat_accounts[2]",
                "admin.chat_accounts[3]"
            ]
        );
        // A label is not a local id.
        let text = format!("{MINIMAL}admin:\n  chat_accounts: [Admin]\n");
        assert!(matches!(parse(&text), Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn spawn_templates_name_a_file() {
        let text = MINIMAL.replace(
            "world:\n",
            "world:\n  spawn_templates: /srv/troveps/content/s1.spawn-templates.jsonl\n",
        );
        assert_eq!(
            parse(&text).unwrap().world.spawn_templates,
            Some(PathBuf::from(
                "/srv/troveps/content/s1.spawn-templates.jsonl"
            ))
        );
        // Not tied to loopback: the file holds mob births, no player's data.
        let lan = text.replace("as: [127.0.0.1:6560]", "as: [10.0.1.12:6560]");
        assert!(parse(&lan).is_ok());
        let text = MINIMAL.replace("world:\n", "world:\n  spawn_templates: ''\n");
        assert_eq!(issue_keys(&text), ["world.spawn_templates"]);
    }

    #[test]
    fn product_books_and_class_templates_name_files() {
        let text = MINIMAL.replace(
            "world:\n",
            "world:\n  product_books: /srv/troveps/content/s1.product-books.jsonl\n  \
             class_templates: /srv/troveps/content/s1.class-templates.jsonl\n",
        );
        let config = parse(&text).unwrap();
        assert_eq!(
            config.world.product_books,
            Some(PathBuf::from("/srv/troveps/content/s1.product-books.jsonl"))
        );
        assert_eq!(
            config.world.class_templates,
            Some(PathBuf::from(
                "/srv/troveps/content/s1.class-templates.jsonl"
            ))
        );
        // Either alone, and neither, are fine; neither is the default.
        let books = MINIMAL.replace("world:\n", "world:\n  product_books: /srv/p.jsonl\n");
        assert_eq!(parse(&books).unwrap().world.class_templates, None);
        let templates = MINIMAL.replace("world:\n", "world:\n  class_templates: /srv/c.jsonl\n");
        assert_eq!(parse(&templates).unwrap().world.product_books, None);
        let minimal = parse(MINIMAL).unwrap();
        assert_eq!(
            (minimal.world.product_books, minimal.world.class_templates),
            (None, None)
        );
        // Not tied to loopback: the books are the store's catalogue, the templates scrubbed.
        let lan = text.replace("as: [127.0.0.1:6560]", "as: [10.0.1.12:6560]");
        assert!(parse(&lan).is_ok());
        for key in ["product_books", "class_templates"] {
            let text = MINIMAL.replace("world:\n", &format!("world:\n  {key}: ''\n"));
            assert_eq!(issue_keys(&text), [format!("world.{key}")]);
        }
    }

    #[test]
    fn world_content_names_its_source() {
        let text = MINIMAL.replace("world:\n", "world:\n  content: placeholder\n");
        assert_eq!(
            parse(&text).unwrap().world.content,
            ContentSource::Placeholder
        );
        let text = MINIMAL.replace("world:\n", "world:\n  content: archives\n");
        assert!(matches!(parse(&text), Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn world_entry_content_names_a_file() {
        let text = MINIMAL.replace(
            "world:\n",
            "world:\n  entry_content: /srv/troveps/content/s1.world-entry.jsonl\n",
        );
        assert_eq!(
            parse(&text).unwrap().world.entry_content,
            Some(PathBuf::from("/srv/troveps/content/s1.world-entry.jsonl"))
        );
        let text = MINIMAL.replace("world:\n", "world:\n  entry_content: ''\n");
        assert_eq!(issue_keys(&text), ["world.entry_content"]);
        // Only on loopback: every player who enters would get the owner's profile.
        let lan = "world:\n  entry_content: /srv/troveps/content/s1.world-entry.jsonl\n";
        for (from, to) in [
            ("as: [127.0.0.1:6560]", "as: [10.0.1.12:6560]"),
            ("world: [127.0.0.1]", "world: [127.0.0.1, 0.0.0.0]"),
        ] {
            let text = MINIMAL.replace("world:\n", lan).replace(from, to);
            assert_eq!(issue_keys(&text), ["world.entry_content"], "{to}");
        }
        let text = MINIMAL
            .replace("world:\n", lan)
            .replace("world: [127.0.0.1]", "world: [127.0.0.1, '::1']");
        assert!(parse(&text).is_ok());
    }

    #[test]
    fn a_profile_template_needs_the_entry_content_and_lifts_the_static_loopback_rule() {
        let both = "world:\n  entry_content: /srv/troveps/content/s1b.world-shared.jsonl\n  \
                    profile_template: /srv/troveps/content/s1b.profile-template.jsonl\n";
        let config = parse(&MINIMAL.replace("world:\n", both)).unwrap();
        assert_eq!(
            config.world.profile_template,
            Some(PathBuf::from(
                "/srv/troveps/content/s1b.profile-template.jsonl"
            ))
        );
        assert_eq!(parse(MINIMAL).unwrap().world.profile_template, None);
        // Without the entry, or with an empty path.
        let alone = MINIMAL.replace(
            "world:\n",
            "world:\n  profile_template: /srv/troveps/content/s1b.profile-template.jsonl\n",
        );
        assert_eq!(issue_keys(&alone), ["world.profile_template"]);
        let empty = MINIMAL.replace(
            "world:\n",
            "world:\n  entry_content: /srv/e.jsonl\n  profile_template: ''\n",
        );
        assert_eq!(issue_keys(&empty), ["world.profile_template"]);
        // Other addresses than loopback pass the static check with a template: loading the files
        // decides (crate::startup::check_entry_exposure).
        for (from, to) in [
            ("as: [127.0.0.1:6560]", "as: [10.0.1.12:6560]"),
            ("world: [127.0.0.1]", "world: [127.0.0.1, 0.0.0.0]"),
        ] {
            let text = MINIMAL.replace("world:\n", both).replace(from, to);
            assert!(parse(&text).is_ok(), "{to}");
        }
    }

    #[test]
    fn built_players_need_the_shared_entry_and_no_template() {
        let built = "install:\n  path: /srv/trove/Live\nlisten:\n  as: [0.0.0.0:6560]\n  world: [10.0.0.2]\n\
                     world:\n  public_world_address: 10.0.0.2\n  entry_content: /srv/e.jsonl\n  \
                     player: built\n  starter_class: bard\n";
        let config = parse(built).unwrap();
        assert_eq!(config.world.player, PlayerSource::Built);
        assert_eq!(config.world.starter_class.as_deref(), Some("bard"));
        // Beyond loopback is fine: nothing of a captured profile reaches a player.
        assert!(!config.non_loopback_listen().is_empty());
        assert_eq!(parse(MINIMAL).unwrap().world.player, PlayerSource::Template);
        // Without the entry file, with a template, with stubs, with an unknown class, on the
        // placeholder content: refused.
        let alone = format!("{MINIMAL}  player: built\n");
        assert_eq!(issue_keys(&alone), ["world.player"]);
        let template = format!(
            "{MINIMAL}  entry_content: /srv/e.jsonl\n  player: built\n  profile_template: /srv/t.jsonl\n"
        );
        assert_eq!(issue_keys(&template), ["world.profile_template"]);
        let unknown = format!(
            "{MINIMAL}  entry_content: /srv/e.jsonl\n  player: built\n  starter_class: wizard\n"
        );
        assert_eq!(issue_keys(&unknown), ["world.starter_class"]);
        let placeholder = format!(
            "{MINIMAL}  entry_content: /srv/e.jsonl\n  player: built\n  content: placeholder\n"
        );
        assert_eq!(issue_keys(&placeholder), ["world.player"]);
        // A starter class without built players means nothing.
        let stray = format!("{MINIMAL}  starter_class: bard\n");
        assert_eq!(issue_keys(&stray), ["world.starter_class"]);
    }

    #[test]
    fn component_stubs_need_the_profile_template() {
        let all = "world:\n  entry_content: /srv/troveps/content/s1b.world-shared.jsonl\n  \
                   profile_template: /srv/troveps/content/s1b.profile-template.jsonl\n  \
                   component_stubs: /srv/troveps/content/s1.component-stubs.jsonl\n";
        let config = parse(&MINIMAL.replace("world:\n", all)).unwrap();
        assert_eq!(
            config.world.component_stubs,
            Some(PathBuf::from(
                "/srv/troveps/content/s1.component-stubs.jsonl"
            ))
        );
        assert_eq!(parse(MINIMAL).unwrap().world.component_stubs, None);
        // Without the template, or with an empty path.
        let alone = MINIMAL.replace(
            "world:\n",
            "world:\n  entry_content: /srv/e.jsonl\n  \
             component_stubs: /srv/troveps/content/s1.component-stubs.jsonl\n",
        );
        assert_eq!(issue_keys(&alone), ["world.component_stubs"]);
        let empty = MINIMAL.replace(
            "world:\n",
            "world:\n  entry_content: /srv/e.jsonl\n  profile_template: /srv/t.jsonl\n  \
             component_stubs: ''\n",
        );
        assert_eq!(issue_keys(&empty), ["world.component_stubs"]);
    }

    #[test]
    fn map_streaming_needs_entry_content_and_a_sane_radius() {
        let entry = "world:\n  entry_content: /srv/troveps/content/s1.world-entry.jsonl\n";
        let on = MINIMAL.replace("world:\n", &format!("{entry}  map_stream: true\n"));
        let config = parse(&on).unwrap();
        assert!(config.world.map_stream);
        assert_eq!(config.world.map_stream_radius, 192);
        assert!(config.warnings().is_empty());

        let alone = MINIMAL.replace("world:\n", "world:\n  map_stream: true\n");
        assert_eq!(issue_keys(&alone), ["world.map_stream"]);
        for radius in [0, 15, 513] {
            let text = on.replace(
                "map_stream: true\n",
                &format!("map_stream: true\n  map_stream_radius: {radius}\n"),
            );
            assert_eq!(issue_keys(&text), ["world.map_stream_radius"], "{radius}");
        }
        let text = on.replace(
            "map_stream: true\n",
            "map_stream: true\n  map_unload: true\n",
        );
        assert!(parse(&text).unwrap().world.map_unload);
        // Unloading without streaming does nothing, which is worth a warning, not a refusal.
        let idle = MINIMAL.replace("world:\n", "world:\n  map_unload: true\n");
        let keys: Vec<String> = parse(&idle)
            .unwrap()
            .warnings()
            .into_iter()
            .map(|w| w.key)
            .collect();
        assert_eq!(keys, ["world.map_unload"]);
    }

    #[test]
    fn captured_map_columns_need_the_entry_and_streaming() {
        let entry = "world:\n  entry_content: /srv/troveps/content/s1.world-entry.jsonl\n";
        let columns = "  map_columns: /srv/troveps/content/s2-conn5.map-columns.jsonl\n";
        let on = MINIMAL.replace("world:\n", &format!("{entry}  map_stream: true\n{columns}"));
        let config = parse(&on).unwrap();
        assert_eq!(
            config.world.map_columns.as_deref(),
            Some(Path::new("/srv/troveps/content/s2-conn5.map-columns.jsonl"))
        );
        assert!(config.warnings().is_empty());

        // Without streaming, without the entry, or with an empty path: refused.
        let no_stream = MINIMAL.replace("world:\n", &format!("{entry}{columns}"));
        assert_eq!(issue_keys(&no_stream), ["world.map_columns"]);
        let alone = MINIMAL.replace("world:\n", &format!("world:\n{columns}"));
        assert_eq!(
            issue_keys(&alone),
            ["world.map_columns", "world.map_columns"]
        );
        let streaming_alone = MINIMAL.replace(
            "world:\n",
            &format!("world:\n  map_stream: true\n{columns}"),
        );
        assert_eq!(
            issue_keys(&streaming_alone),
            ["world.map_stream", "world.map_columns"]
        );
        let empty = on.replace(columns, "  map_columns: ''\n");
        assert_eq!(issue_keys(&empty), ["world.map_columns"]);
    }
}
