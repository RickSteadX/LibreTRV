//! The server: [`ServerBuilder`] takes components that are already loaded and binds everything;
//! [`RunningServer`] reports the bound addresses and shuts down gracefully.

use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use libretrv_admin::AccessPolicy;
use libretrv_frame::FramingKeys;
use libretrv_store::{
    AccountId, Actor, ImportKind, ImportState, Store, StoreError, WorldId, WorldKind,
};
use libretrv_world::adventure::Decorations;
use libretrv_world::dungeons::Kits;
use libretrv_world::golden_thread::Switch;
use libretrv_world::tower::Tower;
use libretrv_world::{EntityIds, ShellTemplate, WorldContent, WorldError};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tracing::{debug, error, info, warn};

use crate::admin::Backend;
use crate::chat::ChatAccounts;
use crate::config::{Config, ContentSource, PlayerDeath};
use crate::net::{Acl, ConnLimiter, ConnPermit, ConnSettings, lock, peer_ip, tune_socket};
use crate::notify::{NoopNotifier, Notifier};
use crate::pending::PendingLogins;
use crate::sessions::Registry;
use crate::store_actor::{StoreActor, StoreHandle};
use crate::telemetry::{Telemetry, TelemetrySettings};
use crate::token::Token;
use crate::traffic::Traffic;
pub use crate::traffic::{Budget, BudgetPeriod};
use crate::world::classes::ClassNumbering;
use crate::world::columns::{
    self, CapturedColumns, ColumnsError, ColumnsSummary, HubModel, HubPlaza, MapBeyond,
    MapStreamSettings, STREAM_RADIUS_RANGE, StreamPacing,
};
use crate::world::content::{
    CLASS_PAGE, Catalog, ClassPage, EventSchedule, HubEntry, MobCatalog, StoreData,
};
use crate::world::host::{
    AdventureGrounds, Contests, GeodeGround, HostRecipe, MapStream, Relaying,
};
use crate::world::ops::WorldOps;
use crate::world::stamp::Blueprints;
use crate::world::{BindError, WorldManager, WorldNet, tables};
use crate::world_threads::{WorldThread, WorldThreads};

/// The origins of the plaza's map columns, when the hub's ground past them is generated
/// (`world.map_beyond: generated`); `None` for the captured path.
fn plaza_origins(terrain: &libretrv_world::ColumnTerrain) -> Option<HashSet<[i32; 2]>> {
    let set = terrain.set()?;
    matches!(set.beyond(), libretrv_world::Beyond::Generated(_))
        .then(|| set.columns().map(|column| column.origin()).collect())
}

/// Warns about what the plaza cut of the hub's model found. One is a spawn whose column is not
/// protected, so that the plaza is the entry's columns. The other is origins next to the plaza
/// that the capture lacks, where generated ground cuts it.
fn plaza_warnings(summary: &ColumnsSummary) {
    let Some(plaza) = &summary.plaza else {
        return;
    };
    if !plaza.around_spawn {
        warn!(
            "the spawn's map column is not protected: the hub's plaza is the entry's columns, \
             generated ground behind them"
        );
    }
    if plaza.missing > 0 {
        warn!(
            origins = plaza.missing,
            "the hub's plaza runs into map columns the capture lacks: generated ground cuts it there \
             (world.map_columns may hold them)"
        );
    }
}

/// Connection-safety limits (`limits` in `trvd.yaml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most simultaneous connections from one source address.
    pub connections_per_ip: u32,
    /// Largest client-to-server frame body, and the most one compressed client frame may
    /// inflate to. Parsing takes roughly 45 times the body size in memory, so this bounds what one
    /// client can make trvd allocate.
    pub max_client_frame: u32,
    /// Largest frame (body and payload) read from a connection that has not logged in yet;
    /// a larger one closes the connection before anything in it is parsed. Capped at
    /// `max_client_frame`.
    pub max_login_frame: u32,
    /// Frame and message anomalies tolerated per connection.
    pub max_anomalies: u32,
    /// Refused logins of unknown accounts kept in memory.
    pub pending_logins: usize,
    /// The chat lines a session may send.
    pub chat: ChatLimits,
    /// The most players logged in at once (`limits.max_players`): a login past it waits in the
    /// login queue (`crate::queue`). `None`, the default, sets no cap.
    pub max_players: Option<usize>,
    /// The most players in one hub, adventure world or Sky Realm, those on their way in among
    /// them (`limits.world_players`): the next goes to another of its kind with room
    /// (`crate::travel`). 64 by default; `None` sets no cap.
    pub world_players: Option<usize>,
}

/// The most players in one world by default (`limits.world_players`): 64, a load the bench
/// holds per world.
pub const WORLD_PLAYERS: usize = 64;

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections_per_ip: 16,
            max_client_frame: 1 << 20,
            max_login_frame: crate::protocol::DEFAULT_MAX_LOGIN_FRAME,
            max_anomalies: 8,
            pending_logins: 32,
            chat: ChatLimits::default(),
            max_players: None,
            world_players: Some(WORLD_PLAYERS),
        }
    }
}

/// The length and pace of a session's chat lines (`limits.chat_line`, `limits.chat_burst`,
/// `limits.chat_refill_ms`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatLimits {
    /// The longest line, in UTF-16 units as the client counts them: 256 by default, what the
    /// client's own chat input holds (chat.swf's input field and `ChatInput.setInput`).
    pub line: u32,
    /// Lines a session may send at once.
    pub burst: u32,
    /// The time after which one more line may be sent, up to `burst`.
    pub refill: Duration,
}

impl Default for ChatLimits {
    fn default() -> Self {
        Self {
            line: 256,
            burst: 8,
            refill: Duration::from_secs(1),
        }
    }
}

/// The file beside `store.db_path` that keeps the byte accounting's day totals
/// (`crate::traffic`).
pub(crate) const TRAFFIC_FILE: &str = "traffic.json";

/// The shortest a send may wait for a client that stopped reading when `timeouts.idle` is off:
/// P1 gives up on a connection after 60 s without data.
pub(crate) const SEND_TIMEOUT_WITHOUT_IDLE: Duration = Duration::from_secs(60);

/// How long a send may wait for a client that takes no data: `timeouts.idle` when it is set,
/// which ends a silent connection anyway. Else as long as the kernel keeps a peer that
/// acknowledges nothing (`timeouts.dead_peer`), at least [`SEND_TIMEOUT_WITHOUT_IDLE`].
pub(crate) fn send_timeout(timeouts: &Timeouts) -> Duration {
    (timeouts.idle).unwrap_or(timeouts.dead_peer.max(SEND_TIMEOUT_WITHOUT_IDLE))
}

/// Timeouts and the keepalive and ping cadences (`timeouts` in `trvd.yaml`; the first map-data
/// ping and the world time timings are not configurable there).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// From connect until the handshake and login are done.
    pub login: Duration,
    /// Client silence after which a connection counts as lost; `None`, the default, disables
    /// the check. It is also the send timeout; with `None`, `dead_peer`, at least 60 s
    /// (`server::send_timeout`).
    pub idle: Option<Duration>,
    /// How dead peers are found instead (crate::net, `tune_socket`): data trvd sent that the
    /// peer's TCP stack leaves unacknowledged this long ends the connection (`TCP_USER_TIMEOUT`).
    pub dead_peer: Duration,
    /// Interval of trvd's `NET_KEEPALIVE` messages on the AS connection, the only one the
    /// official server sends them on (it sent one every 2 s, seen; `timeouts.keepalive` is 30
    /// s by default, the tests' 2 s).
    pub keepalive: Duration,
    /// When the first map-data ping goes out after `WORLD_POST_LOGIN_ACK`
    /// ([`crate::protocol::MAPDATA_FIRST_PING`]).
    pub mapdata_first_ping: Duration,
    /// Interval of the map-data pings ([`crate::protocol::MAPDATA_PING_PERIOD`]).
    pub mapdata_ping: Duration,
    /// Interval of `ReceiveWorldTimeSynchronization` on each world connection in game, the first
    /// one interval after the entry ([`crate::protocol::WORLD_TIME_SYNC_PERIOD`]).
    pub world_time_sync: Duration,
    /// How long a world assignment waits for the world connection.
    pub world_login: Duration,
    /// How long after a world change's transfer the client is told of its new world at the
    /// earliest ([`crate::protocol::WORLD_CHANGE`]).
    pub world_change: Duration,
    /// How long shutdown waits for connections to close.
    pub shutdown_grace: Duration,
    /// The login step's answer, by its type, that is never sent (`timeouts.hold_answer`, for a
    /// test with the real client).
    pub hold_answer: Option<u32>,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            login: Duration::from_secs(30),
            idle: None,
            dead_peer: Duration::from_secs(60),
            keepalive: Duration::from_secs(2),
            mapdata_first_ping: crate::protocol::MAPDATA_FIRST_PING,
            mapdata_ping: crate::protocol::MAPDATA_PING_PERIOD,
            world_time_sync: crate::protocol::WORLD_TIME_SYNC_PERIOD,
            world_login: Duration::from_secs(60),
            world_change: crate::protocol::WORLD_CHANGE,
            shutdown_grace: Duration::from_secs(10),
            hold_answer: None,
        }
    }
}

/// Why the server could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// No store was given to the builder.
    #[error("no store configured")]
    NoStore,
    /// No hub entry was given to the builder ([`ServerBuilder::hub_entry`]).
    #[error(
        "no hub entry configured: trvd builds its players into the shared entry of \
         world.entry_content or of the archive hub (world.hub: archive)"
    )]
    NoHubEntry,
    /// A builder setting is unusable.
    #[error("invalid setting: {0}")]
    Invalid(String),
    /// The database could not be opened or prepared.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// The store thread could not be started or stopped working.
    #[error("store thread: {0}")]
    StoreThread(String),
    /// A game listener could not be bound.
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        /// The address.
        addr: SocketAddr,
        /// The error.
        #[source]
        source: io::Error,
    },
    /// The admin socket could not be created.
    #[error("admin socket {}: {source}", path.display())]
    Admin {
        /// The socket path.
        path: PathBuf,
        /// The error.
        #[source]
        source: io::Error,
    },
    /// The worlds could not be set up (the hub could not be created or loaded, or the class
    /// numbering does not fit the class table).
    #[error("worlds: {0}")]
    World(#[from] WorldError),
    /// Map streaming is on, but the entry's map columns cannot be streamed from.
    #[error("map streaming (world.map_stream): {0}")]
    MapColumns(#[from] ColumnsError),
    /// More worlds exist than ports lie between `world.port_base` and 65535.
    #[error(
        "the store has {worlds} worlds, more than the ports from world.port_base {base} to 65535"
    )]
    TooManyWorlds {
        /// Worlds in the store.
        worlds: usize,
        /// The first world port.
        base: u16,
    },
}

impl From<BindError> for StartError {
    fn from(error: BindError) -> Self {
        Self::Bind {
            addr: error.addr,
            source: error.source,
        }
    }
}

enum StoreSource {
    Open(Store),
    Path(PathBuf),
}

/// The geode hub trvd serves from the atlas and its portals (`world.geode_hub`,
/// [`ServerBuilder::geode_hub`]): its captured entry, with the hub entry's players built in
/// ([`HubEntry::sibling`]), and the captured map columns past the entry's.
#[derive(Debug, Clone)]
pub struct GeodeHub {
    /// What a player entering it gets.
    pub entry: Arc<HubEntry>,
    /// Its captured columns past the entry's (`world.geode_hub.map_columns`); they need
    /// [`ServerBuilder::map_stream`], as the hub's do.
    pub map_columns: Option<Arc<CapturedColumns>>,
}

/// The admin socket settings.
#[derive(Debug, Clone)]
struct AdminSocket {
    path: PathBuf,
    group: Option<u32>,
}

/// Builds a server from already-loaded components.
/// Defaults suit tests; a store and the hub entry ([`ServerBuilder::hub_entry`]) are required.
pub struct ServerBuilder {
    keys: FramingKeys,
    version_check: String,
    build_profile: Option<String>,
    store: Option<StoreSource>,
    as_addrs: Vec<SocketAddr>,
    /// The login endpoint's listeners (`listen.auth`).
    auth_addrs: Vec<SocketAddr>,
    world_ips: Vec<IpAddr>,
    world_port_base: u16,
    public_world_address: String,
    allowed_cidrs: Vec<IpNet>,
    admin: Option<AdminSocket>,
    /// The moderator socket (`admin.mod_socket`), served beside the admin socket.
    moderator: Option<AdminSocket>,
    limits: Limits,
    timeouts: Timeouts,
    hub_entry: Option<Arc<HubEntry>>,
    notifier: Arc<dyn Notifier>,
    world_content: Option<Arc<WorldContent>>,
    class_numbering: Option<ClassNumbering>,
    chat_accounts: Vec<AccountId>,
    /// The accounts whose `!` lines are moderation commands alone (`admin.moderators`).
    chat_moderators: Vec<AccountId>,
    /// Days a login's address is kept (`admin.address_days`).
    address_days: u32,
    mobs: Option<Arc<MobCatalog>>,
    map_stream: Option<MapStreamSettings>,
    map_columns: Option<Arc<CapturedColumns>>,
    map_beyond: MapBeyond,
    geode_hub: Option<GeodeHub>,
    store_data: Option<Arc<StoreData>>,
    blueprints: Option<Arc<Blueprints>>,
    decorations: Option<Arc<Decorations>>,
    dungeons: Option<Kits>,
    sky_arrival: Option<Arc<libretrv_content::dungeon::Kit>>,
    hub_plaza: Option<crate::world::columns::HubPlaza>,
    sky_marker: Option<Arc<libretrv_content::blueprint::Blueprint>>,
    spawn_shrines: Option<Arc<libretrv_world::adventure::shrines::ShrinePads>>,
    delve_rooms: Option<Arc<libretrv_world::delves::ground::templates::Rooms>>,
    cave_kits: Option<Arc<libretrv_world::geode::ground::CaveKits>>,
    geode_caves: bool,
    adventure2: Vec<libretrv_world::worlds::WorldKey>,
    tower: Option<Arc<Tower>>,
    adventure_stream: MapStreamSettings,
    backups: crate::moderation::BackupPlan,
    ore_scale: Option<libretrv_world::adventure::ore::NodeScale>,
    column_level: u32,
    stream_pacing: StreamPacing,
    player_death: bool,
    void_rescue: libretrv_world::void_rescue::VoidRescue,
    /// `world.shed_on_rest`: a world that falls asleep lets go of its ground's caches.
    pub(crate) shed_on_rest: bool,
    /// `world.chaos_forge_event`: the Chaos Forge's weekly event is on.
    pub(crate) chaos_forge_event: bool,
    /// `world.snap_back`: an impossible teleport is put back; off unless the config says so.
    pub(crate) snap_back: bool,
    /// `world.email_opt_in`: every player counts as opted in to the e-mails.
    pub(crate) email_opt_in: bool,
    /// The config switches on (`crate::reach::on`); none in a builder unless set.
    pub(crate) switches: BTreeSet<Switch>,
    /// `world.delves`: the players reach the Delves (`crate::delves`); the config's default on, a
    /// builder's off unless set.
    pub(crate) delves: bool,
    /// The Delve Gateways served, read from the install with `world.content: install`
    /// (`crate::delves::private`); none otherwise.
    pub(crate) gateway_kinds: Arc<crate::delves::private::GatewayKinds>,
    contests: bool,
    world_lifetime: Option<Duration>,
    world_idle_stop: Option<Duration>,
    keep_ready: usize,
    calendar: Arc<crate::world::content::Calendar>,
    telemetry: TelemetrySettings,
    /// Whether the map-data frames after the entry go compressed (`world.map_deflate`).
    pub(crate) map_deflate: bool,
    /// The dungeon archive's `poi` folder the coin games' maps are read from
    /// (`world.dungeon_archive`).
    minigame_archive: Option<PathBuf>,
    relaying: Relaying,
    budget: Option<Budget>,
    /// Where the accounting keeps its day totals (beside `store.db_path`); `None` keeps none.
    traffic_file: Option<PathBuf>,
    /// Who may log in and how (`auth`).
    auth: crate::identity::AuthSettings,
    /// The folder of world data files read over the built-in ones (`world.data_dir`).
    data_dir: Option<PathBuf>,
    /// trvd.yaml, which `server.reload` reads again (`crate::reload`); none in tests.
    reload_from: Option<crate::reload::ConfigSource>,
    /// Days the item ledger keeps (`store.item_log_days`).
    item_log_days: u32,
    /// The metrics scrape endpoint's listeners (`listen.metrics`, `crate::operations`).
    metrics_addrs: Vec<SocketAddr>,
}

impl std::fmt::Debug for ServerBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerBuilder")
            .field("keys", &self.keys)
            .field("version_check", &self.version_check)
            .field("build_profile", &self.build_profile)
            .field("as_addrs", &self.as_addrs)
            .field("world_ips", &self.world_ips)
            .field("world_port_base", &self.world_port_base)
            .field("public_world_address", &self.public_world_address)
            .field("allowed_cidrs", &self.allowed_cidrs)
            .field("admin", &self.admin)
            .field("limits", &self.limits)
            .field("timeouts", &self.timeouts)
            .field("chat_accounts", &self.chat_accounts)
            .field("mobs", &self.mobs)
            .field("map_stream", &self.map_stream)
            .field("map_columns", &self.map_columns)
            .field("map_beyond", &self.map_beyond)
            .field("blueprints", &self.blueprints)
            .field("telemetry", &self.telemetry)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

impl ServerBuilder {
    /// A builder with the framing key and IV and the version-check string clients must send.
    #[must_use]
    pub fn new(keys: FramingKeys, version_check: impl Into<String>) -> Self {
        Self {
            keys,
            version_check: version_check.into(),
            build_profile: None,
            store: None,
            as_addrs: vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 0))],
            auth_addrs: Vec::new(),
            world_ips: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            world_port_base: 0,
            public_world_address: Ipv4Addr::LOCALHOST.to_string(),
            allowed_cidrs: vec![
                IpNet::V4(Ipv4Net::new_assert(Ipv4Addr::LOCALHOST, 8)),
                IpNet::V6(Ipv6Net::new_assert(Ipv6Addr::LOCALHOST, 128)),
            ],
            admin: None,
            moderator: None,
            limits: Limits::default(),
            timeouts: Timeouts::default(),
            hub_entry: None,
            notifier: Arc::new(NoopNotifier),
            world_content: None,
            class_numbering: None,
            chat_accounts: Vec::new(),
            chat_moderators: Vec::new(),
            address_days: 30,
            mobs: None,
            map_stream: None,
            map_columns: None,
            map_beyond: MapBeyond::default(),
            geode_hub: None,
            store_data: None,
            blueprints: None,
            decorations: None,
            dungeons: None,
            sky_arrival: None,
            hub_plaza: None,
            sky_marker: None,
            spawn_shrines: None,
            delve_rooms: None,
            cave_kits: None,
            geode_caves: false,
            adventure2: Vec::new(),
            tower: None,
            adventure_stream: MapStreamSettings::default(),
            backups: crate::moderation::BackupPlan::default(),
            ore_scale: None,
            column_level: libretrv_content::kiwi::COLUMN_DEFLATE_LEVEL,
            stream_pacing: StreamPacing::SERVED,
            player_death: true,
            void_rescue: libretrv_world::void_rescue::VoidRescue::default(),
            shed_on_rest: false,
            chaos_forge_event: false,
            snap_back: false,
            email_opt_in: false,
            switches: BTreeSet::new(),
            delves: false,
            gateway_kinds: Arc::default(),
            contests: true,
            world_lifetime: None,
            world_idle_stop: None,
            keep_ready: 0,
            calendar: Arc::new(crate::world::content::Calendar::off()),
            telemetry: TelemetrySettings::default(),
            map_deflate: true,
            relaying: Relaying::default(),
            budget: None,
            traffic_file: None,
            minigame_archive: None,
            auth: crate::identity::AuthSettings::default(),
            data_dir: None,
            reload_from: None,
            item_log_days: 30,
            metrics_addrs: Vec::new(),
        }
    }

    /// A builder for `config`: listeners, world ports, access, admin socket (its group resolved
    /// in `/etc/group`), the chat command accounts, store path, limits and timeouts.
    pub fn from_config(
        config: &Config,
        keys: FramingKeys,
        version_check: impl Into<String>,
        build_profile: Option<String>,
    ) -> Result<Self, StartError> {
        let group = match &config.admin.group {
            None => None,
            Some(name) => Some(resolve_group(name).map_err(|source| StartError::Admin {
                path: config.admin.socket.clone(),
                source,
            })?),
        };
        let mod_group = match &config.admin.mod_group {
            None => None,
            Some(name) => Some(resolve_group(name).map_err(|source| StartError::Admin {
                path: config.admin.mod_socket.clone(),
                source,
            })?),
        };
        let (limits, timeouts) = config.runtime_limits();
        let mut builder = Self::new(keys, version_check)
            .store_path(&config.store.db_path)
            .as_listen(config.listen.as_addrs.clone())
            .auth_listen(config.listen.auth.clone())
            .world_listen(config.listen.world.clone())
            .world_ports(config.world.port_base)
            .public_world_address(config.world.public_world_address.clone())
            .allowed_cidrs(config.access.allowed_cidrs.clone())
            .admin_socket(&config.admin.socket, group)
            .backups(config.store.backup_plan())
            .chat_accounts(
                config
                    .admin
                    .chat_accounts
                    .iter()
                    .map(|&id| AccountId(id))
                    .collect(),
            )
            .chat_moderators(
                config
                    .admin
                    .moderators
                    .iter()
                    .map(|&id| AccountId(id))
                    .collect(),
            )
            .address_days(config.admin.address_days)
            .limits(limits)
            .timeouts(timeouts);
        if mod_group.is_some() {
            builder = builder.moderator_socket(&config.admin.mod_socket, mod_group);
        }
        if config.world.content == ContentSource::Install {
            builder = builder.blueprints(Arc::new(Blueprints::from_install(&config.install.path)));
        }
        if config.world.map_stream {
            builder = builder.map_stream(MapStreamSettings {
                radius: config.world.map_stream_radius,
            });
        }
        builder = builder.adventure_stream(MapStreamSettings {
            radius: config.world.map_stream_radius,
        });
        builder = builder.map_beyond(config.world.beyond());
        builder.ore_scale = config.world.ore_node_scale;
        builder.column_level = config.world.column_deflate_level;
        builder = builder.player_death(config.world.player_death == PlayerDeath::Experimental);
        builder.void_rescue = config.world.void_rescue;
        builder.shed_on_rest = config.world.shed_on_rest;
        builder.chaos_forge_event = config.world.chaos_forge_event;
        builder.snap_back = config.world.snap_back;
        builder.email_opt_in = config.world.email_opt_in;
        builder.switches = (Switch::ALL.into_iter())
            .filter(|switch| crate::reach::on(*switch, config))
            .collect();
        builder.delves = config.world.delves;
        if config.world.delves && config.world.content == ContentSource::Install {
            let kinds = crate::delves::private::GatewayKinds::from_install(&config.install.path);
            builder.gateway_kinds = Arc::new(kinds);
        }
        builder.contests = config.leaderboards.contests;
        builder = builder.world_lifetime(
            (config.world.lifetime > 0).then(|| Duration::from_secs(config.world.lifetime * 60)),
        );
        builder = builder.world_idle_stop(
            (config.world.idle_stop > 0).then(|| Duration::from_secs(config.world.idle_stop * 60)),
        );
        builder.keep_ready = config.world.keep_ready.into();
        builder.calendar = Arc::new(config.world.calendar());
        builder.map_deflate = config.world.map_deflate;
        builder.build_profile = build_profile;
        builder.telemetry = config.telemetry_settings();
        builder = builder.network(&config.network);
        builder.traffic_file = Some(config.store.db_path.with_file_name(TRAFFIC_FILE));
        builder.data_dir.clone_from(&config.world.data_dir);
        builder.item_log_days = config.store.item_log_days;
        builder.metrics_addrs.clone_from(&config.listen.metrics);
        if config.world.content == ContentSource::Install {
            builder
                .minigame_archive
                .clone_from(&config.world.dungeon_archive);
        }
        Ok(builder)
    }

    /// Who may log in and how (`auth`).
    #[must_use]
    pub fn auth(mut self, auth: crate::identity::AuthSettings) -> Self {
        self.auth = auth;
        self
    }

    /// The login endpoint's listeners (`listen.auth`, `crate::web`); none by default.
    #[must_use]
    pub fn auth_listen(mut self, addrs: Vec<SocketAddr>) -> Self {
        self.auth_addrs = addrs;
        self
    }

    /// The metrics scrape endpoint's listeners (`listen.metrics`, `crate::operations`); none by
    /// default.
    #[must_use]
    pub fn metrics_listen(mut self, addrs: Vec<SocketAddr>) -> Self {
        self.metrics_addrs = addrs;
        self
    }

    /// A folder of world data files read over the built-in ones, at start and at each
    /// `server.reload` (`world.data_dir`, `crate::reload`); none by default.
    #[must_use]
    pub fn data_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(dir.into());
        self
    }

    /// trvd.yaml as trvd was started from it, which `server.reload` and SIGHUP read again, and
    /// the client build let in, whose patch a reload lets in (`crate::reload`).
    #[must_use]
    pub fn reload_from(mut self, source: crate::reload::ConfigSource) -> Self {
        self.reload_from = Some(source);
        self
    }

    /// How trvd frames and relays what it sends, and the budget its byte accounting warns about
    /// (`network`); trvd.yaml's defaults by default.
    #[must_use]
    pub fn network(mut self, network: &crate::config::NetworkConfig) -> Self {
        self.relaying = network.relaying();
        self.budget = network.budget();
        self
    }

    /// How the telemetry runs (`telemetry`); on, with its records in memory, by default.
    #[must_use]
    pub fn telemetry(mut self, settings: TelemetrySettings) -> Self {
        self.telemetry = settings;
        self
    }

    /// The protocol profile's build id, reported by `trvctl status`.
    #[must_use]
    pub fn build_profile(mut self, build: impl Into<String>) -> Self {
        self.build_profile = Some(build.into());
        self
    }

    /// Uses an open store.
    #[must_use]
    pub fn store(mut self, store: Store) -> Self {
        self.store = Some(StoreSource::Open(store));
        self
    }

    /// Opens (creating if needed) the store at `path` when starting.
    #[must_use]
    pub fn store_path(mut self, path: impl AsRef<Path>) -> Self {
        self.store = Some(StoreSource::Path(path.as_ref().to_owned()));
        self
    }

    /// AS listeners (port 0 picks a free port).
    #[must_use]
    pub fn as_listen(mut self, addrs: Vec<SocketAddr>) -> Self {
        self.as_addrs = addrs;
        self
    }

    /// Addresses every world instance binds.
    #[must_use]
    pub fn world_listen(mut self, ips: Vec<IpAddr>) -> Self {
        self.world_ips = ips;
        self
    }

    /// World ports: instance `n` binds `base + n`, with no limit but port 65535; with `base` 0
    /// every instance gets a free port from the OS (the same one on every world address).
    #[must_use]
    pub fn world_ports(mut self, base: u16) -> Self {
        self.world_port_base = base;
        self
    }

    /// The address put in world assignments.
    #[must_use]
    pub fn public_world_address(mut self, address: impl Into<String>) -> Self {
        self.public_world_address = address.into();
        self
    }

    /// Source networks allowed to connect.
    #[must_use]
    pub fn allowed_cidrs(mut self, nets: Vec<IpNet>) -> Self {
        self.allowed_cidrs = nets;
        self
    }

    /// Serves the admin endpoint on `path` (mode 0660, owned by `group` when given).
    #[must_use]
    pub fn admin_socket(mut self, path: impl AsRef<Path>, group: Option<u32>) -> Self {
        self.admin = Some(AdminSocket {
            path: path.as_ref().to_owned(),
            group,
        });
        self
    }

    /// Serves the moderator endpoint on `path` (mode 0660, owned by `group` when given): the
    /// moderation methods alone, for `group` and the admin socket's peers
    /// ([`libretrv_admin::AccessPolicy::moderators`]).
    #[must_use]
    pub fn moderator_socket(mut self, path: impl AsRef<Path>, group: Option<u32>) -> Self {
        self.moderator = Some(AdminSocket {
            path: path.as_ref().to_owned(),
            group,
        });
        self
    }

    /// The local accounts whose `!` chat lines are moderation commands alone
    /// (`admin.moderators`: `!kick`, `!mute`, `!ban`, `!reports` ...).
    #[must_use]
    pub fn chat_moderators(mut self, accounts: Vec<AccountId>) -> Self {
        self.chat_moderators = accounts;
        self
    }

    /// Days a login's address is kept for alt links (`admin.address_days`); 0 keeps none.
    #[must_use]
    pub fn address_days(mut self, days: u32) -> Self {
        self.address_days = days;
        self
    }

    /// Where and how often the database is copied (`store.backup_*`; `crate::moderation`).
    #[must_use]
    pub fn backups(mut self, plan: crate::moderation::BackupPlan) -> Self {
        self.backups = plan;
        self
    }

    /// The local accounts whose chat lines starting with `!` are admin commands
    /// (`admin.chat_accounts`: `!help`, `!where`, `!spawn`, `!despawn`); empty, the default,
    /// turns chat commands off.
    #[must_use]
    pub fn chat_accounts(mut self, accounts: Vec<AccountId>) -> Self {
        self.chat_accounts = accounts;
        self
    }

    /// The mobs an admin's `!spawn` brings into being, born from the install's prefabs
    /// ([`MobCatalog`]). Without them `!spawn` answers that it needs the game's files.
    #[must_use]
    pub fn mobs(mut self, mobs: Arc<MobCatalog>) -> Self {
        self.mobs = Some(mobs);
        self
    }

    /// The store's rows in data/store.yaml's form, in place of the file built in
    /// ([`StoreData::builtin`]).
    #[must_use]
    pub fn store_data(mut self, data: Arc<StoreData>) -> Self {
        self.store_data = Some(data);
        self
    }

    /// The blueprints an admin's `!stamp` places (for the binary, the
    /// install's when `world.content` is the install, opened on first use). Without them `!stamp`
    /// and `!blueprints` answer that none are loaded.
    #[must_use]
    pub fn blueprints(mut self, blueprints: Arc<Blueprints>) -> Self {
        self.blueprints = Some(blueprints);
        self
    }

    /// How far an adventure world's columns stream around a player (`world.map_stream_radius`;
    /// libretrv-world's default radius otherwise). An adventure world's columns always stream: its
    /// ground is generated.
    #[must_use]
    pub fn adventure_stream(mut self, settings: MapStreamSettings) -> Self {
        self.adventure_stream = settings;
        self
    }

    /// How map streaming paces the columns past a player's entry: [`StreamPacing::SERVED`] by
    /// default; trvd's tests stream at once ([`StreamPacing::IMMEDIATE`]).
    #[must_use]
    pub fn stream_pacing(mut self, pacing: StreamPacing) -> Self {
        self.stream_pacing = pacing;
        self
    }

    /// The decorations the adventure worlds' ground grows (for the binary, the install's
    /// environment blueprints). Without them their ground is bare.
    #[must_use]
    pub fn decorations(mut self, decorations: Arc<Decorations>) -> Self {
        self.decorations = Some(decorations);
        self
    }

    /// The dungeon kits the adventure worlds place (for the binary, `world.dungeons`'s or
    /// trvd's own lairs, `crate::startup::load_dungeons`); none by default.
    #[must_use]
    pub fn dungeons(mut self, dungeons: Kits) -> Self {
        self.dungeons = Some(dungeons);
        self
    }

    /// The Sky Realm's arrival island, the dungeon archive's blueprint read as a one-piece kit (for
    /// the binary, `crate::startup::load_sky_arrival`); none by default, and the Sky Realm stands
    /// on a stand-in (`libretrv_world::adventure::sky`).
    #[must_use]
    pub fn sky_arrival(mut self, kit: Arc<libretrv_content::dungeon::Kit>) -> Self {
        self.sky_arrival = Some(kit);
        self
    }

    /// The hub's plaza blueprint (for the binary, `crate::startup::load_hub_plaza`), written over
    /// the plaza's columns with generated ground behind them (`libretrv_world::hub_plaza`); none by
    /// default, and the plaza is the captured one.
    #[must_use]
    pub fn hub_plaza(mut self, plaza: crate::world::columns::HubPlaza) -> Self {
        self.hub_plaza = Some(plaza);
        self
    }

    /// The blueprint stamped over a Sky Realm lair whose quest ends (for the binary,
    /// `crate::startup::load_sky_marker`); none by default, and an end marks nothing.
    #[must_use]
    pub fn sky_marker(mut self, marker: Arc<libretrv_content::blueprint::Blueprint>) -> Self {
        self.sky_marker = Some(marker);
        self
    }

    /// The spawn pads of the adventure worlds' starting zones (for the binary,
    /// `crate::startup::load_spawn_shrines`); none by default, and no shrine stands
    /// (`libretrv_world::adventure::shrines`).
    #[must_use]
    pub fn spawn_shrines(
        mut self,
        pads: Arc<libretrv_world::adventure::shrines::ShrinePads>,
    ) -> Self {
        self.spawn_shrines = Some(pads);
        self
    }

    /// The delves' room templates (for the binary, the dungeon archive's,
    /// `crate::startup::load_delves`); none by default, and the delves stand on trvd's own rooms
    /// (`libretrv_world::delves::ground::fallback`).
    #[must_use]
    pub fn delve_rooms(
        mut self,
        rooms: Arc<libretrv_world::delves::ground::templates::Rooms>,
    ) -> Self {
        self.delve_rooms = Some(rooms);
        self
    }

    /// The caves' kits (for the binary, the dungeon archive's, `crate::startup::load_cave_kits`);
    /// none by default, and a cave stands on its ground's own (`libretrv_world::geode::ground`).
    #[must_use]
    pub fn cave_kits(mut self, kits: Arc<libretrv_world::geode::ground::CaveKits>) -> Self {
        self.cave_kits = Some(kits);
        self
    }

    /// `world.geode_caves`: the geode hub's cave portals lead into the caves
    /// (`crate::world::host::geode::travel`); off by default, the portals cancelled.
    #[must_use]
    pub fn geode_caves(mut self, on: bool) -> Self {
        self.geode_caves = on;
        self
    }

    /// `world.everdark`: the atlas's Shores of the Everdark items lead into the Everdark
    /// (`crate::travel`); off by default, their joins refused as before.
    #[must_use]
    pub fn everdark(self, on: bool) -> Self {
        self.adventure2_served(libretrv_world::worlds::adventure2::EVERDARK, on)
    }

    /// `world.drowned`: the atlas's Drowned World items and its placed portals lead into the
    /// Drowned World (`crate::travel`); off by default.
    #[must_use]
    pub fn drowned(self, on: bool) -> Self {
        self.adventure2_served(libretrv_world::worlds::adventure2::DROWNED, on)
    }

    /// `world.skylands`: the atlas's Cursed Skylands items and its placed portals lead into the
    /// Cursed Skylands (`crate::travel`); off by default.
    #[must_use]
    pub fn skylands(self, on: bool) -> Self {
        self.adventure2_served(libretrv_world::worlds::adventure2::SKYLANDS, on)
    }

    /// The adventure2 world of the built-in file `key` served (`on`) or not; nothing for a file not
    /// built in.
    fn adventure2_served(mut self, key: &str, on: bool) -> Self {
        let Some(key) = libretrv_world::worlds::WorldKey::of(key) else {
            if on {
                warn!(
                    key,
                    "no adventure2 file of that key is built in; its switch does nothing"
                );
            }
            return self;
        };
        self.adventure2.retain(|served| *served != key);
        if on {
            self.adventure2.push(key);
        }
        self
    }

    /// The Shadow Tower: its lobby and runs (`crate::tower`; for the binary, of `world.dungeons`'s
    /// kits, `crate::startup::load_tower`); none by default, and the atlas's lobby is refused.
    #[must_use]
    pub fn tower(mut self, tower: Arc<Tower>) -> Self {
        self.tower = Some(tower);
        self
    }

    /// Streams the hub's map columns past the entry's as players walk (`world.map_stream`): the
    /// entry content must send map columns ([`crate::world::columns`]). Off by default.
    #[must_use]
    pub fn map_stream(mut self, settings: MapStreamSettings) -> Self {
        self.map_stream = Some(settings);
        self
    }

    /// The captured map columns past the entry's (`world.map_columns`): with generated ground they
    /// bring the plaza's columns past the entry's. Needs [`ServerBuilder::map_stream`].
    #[must_use]
    pub fn map_columns(mut self, columns: Arc<CapturedColumns>) -> Self {
        self.map_columns = Some(columns);
        self
    }

    /// The dungeon archive's `poi` folder (`world.dungeon_archive`), whose maps the coin games and
    /// the PvP matches are played on; set from the configuration with the install's content.
    #[must_use]
    pub fn minigame_archive(mut self, root: PathBuf) -> Self {
        self.minigame_archive = Some(root);
        self
    }

    /// The geode hub (`world.geode_hub`; `crate::travel`): served on its first visit from the
    /// atlas's geode item or a geode hub portal. Without it, the default, those are refused.
    #[must_use]
    pub fn geode_hub(mut self, geode: GeodeHub) -> Self {
        self.geode_hub = Some(geode);
        self
    }

    /// What lies past the hub's plaza (`world.map_beyond`, `world.map_seed`;
    /// [`crate::world::columns`]): by default generated ground, [`MapBeyond::Captured`] the
    /// captured.
    #[must_use]
    pub fn map_beyond(mut self, beyond: MapBeyond) -> Self {
        self.map_beyond = beyond;
        self
    }

    /// Whether a hit that takes a player to 0 kills it, the default, or knocks it out
    /// (`world.player_death`; [`libretrv_world::combat`]).
    #[must_use]
    pub fn player_death(mut self, on: bool) -> Self {
        self.player_death = on;
        self
    }

    /// How long a hub or an adventure world lives (`world.lifetime`): past it newcomers get a
    /// fresh world and it goes once its last player has left
    /// ([`libretrv_world::RegistryOptions::world_lifetime`]). `None`, the default, keeps every world.
    #[must_use]
    pub fn world_lifetime(mut self, lifetime: Option<Duration>) -> Self {
        self.world_lifetime = lifetime;
        self
    }

    /// How long an adventure world, the Sky Realm or the Shadow Tower's lobby may stay empty
    /// before it stops (`world.idle_stop`, `crate::travel::end_idle_worlds`). `None`, the
    /// default, keeps them.
    #[must_use]
    pub fn world_idle_stop(mut self, idle: Option<Duration>) -> Self {
        self.world_idle_stop = idle;
        self
    }

    /// How many worlds are made ahead of their visitors in quiet moments (`world.keep_ready`,
    /// `crate::travel::ready`): 0, the default, none. Only with the store in a file, where each
    /// world has a thread of its own.
    #[must_use]
    pub fn keep_ready(mut self, worlds: usize) -> Self {
        self.keep_ready = worlds;
        self
    }

    /// Connection-safety limits.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Timeouts and keepalive cadence.
    #[must_use]
    pub fn timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    /// What the server sends while a player enters a world, and the players it builds into it
    /// ([`HubEntry`]); player entity ids start above its [`HubEntry::highest_entity_id`]. Required.
    #[must_use]
    pub fn hub_entry(mut self, entry: Arc<HubEntry>) -> Self {
        self.hub_entry = Some(entry);
        self
    }

    /// Where lifecycle notifications go (`sd_notify` in the binary).
    #[must_use]
    pub fn notifier(mut self, notifier: Arc<dyn Notifier>) -> Self {
        self.notifier = notifier;
        self
    }

    /// The block palette and the class table of the worlds (the binary reads them from the
    /// install, `world.content`).
    #[must_use]
    pub fn world_content(mut self, content: Arc<WorldContent>) -> Self {
        self.world_content = Some(content);
        self
    }

    /// How the client's class numbers map to the class table (crate::world::classes); by default
    /// the exe's class enum, [`ClassNumbering::observed`], for the world content's classes.
    #[must_use]
    pub fn class_numbering(mut self, numbering: ClassNumbering) -> Self {
        self.class_numbering = Some(numbering);
        self
    }

    fn check(&self) -> Result<(), StartError> {
        let invalid = |message: &str| Err(StartError::Invalid(message.to_owned()));
        if self.as_addrs.is_empty() {
            return invalid("no AS listen address");
        }
        if self.world_ips.is_empty() {
            return invalid("no world listen address");
        }
        if self.public_world_address.is_empty() {
            return invalid("no public world address");
        }
        if self.version_check.trim().is_empty() {
            return invalid("empty version-check string");
        }
        let timeouts = &self.timeouts;
        if timeouts.login.is_zero()
            || timeouts.keepalive.is_zero()
            || timeouts.mapdata_ping.is_zero()
            || timeouts.world_time_sync.is_zero()
            || timeouts.world_login.is_zero()
            || timeouts.dead_peer.is_zero()
            || timeouts.idle.is_some_and(|idle| idle.is_zero())
        {
            return invalid("timeouts must be longer than zero (idle: None disables it)");
        }
        if self.limits.connections_per_ip == 0 {
            return invalid("connections_per_ip is 0: no client could connect");
        }
        if self.limits.max_login_frame < 16 {
            return invalid("max_login_frame is below 16 bytes: no login could be read");
        }
        let geode_columns = self
            .geode_hub
            .as_ref()
            .and_then(|geode| geode.map_columns.as_ref());
        if (self.map_columns.is_some() || geode_columns.is_some()) && self.map_stream.is_none() {
            return invalid("captured map columns need map streaming (world.map_stream)");
        }
        if let Some(stream) = &self.map_stream
            && !STREAM_RADIUS_RANGE.contains(&stream.radius)
        {
            return invalid(&format!(
                "the map streaming radius {} lies outside {} to {} blocks",
                stream.radius,
                STREAM_RADIUS_RANGE.start(),
                STREAM_RADIUS_RANGE.end()
            ));
        }
        Ok(())
    }

    /// Opens the store, sets the worlds up (libretrv-world creates the hub on first start, with its
    /// protected centre), binds every listener and the admin socket, and only then reports ready.
    pub async fn start(self) -> Result<RunningServer, StartError> {
        self.check()?;
        let Some(source) = self.store else {
            return Err(StartError::NoStore);
        };
        let Some(entry) = self.hub_entry.clone() else {
            return Err(StartError::NoHubEntry);
        };
        let notifier = Arc::clone(&self.notifier);
        notifier.status("starting: opening the store");
        let store = match source {
            StoreSource::Open(store) => store,
            StoreSource::Path(path) => tokio::task::spawn_blocking(move || Store::open(path))
                .await
                .map_err(|error| StartError::StoreThread(error.to_string()))??,
        };
        // A file has room for a connection a world (crate::world_threads); a store in memory
        // runs every world on the store thread.
        let db_path = store.path();
        let actor =
            StoreActor::spawn(store).map_err(|error| StartError::StoreThread(error.to_string()))?;
        let store = actor.handle();
        store
            .call(prepare_store)
            .await
            .map_err(|error| StartError::StoreThread(error.to_string()))??;
        // The maintenance lock and the message of the day an admin set (`crate::moderation`).
        let (locked, motd) = store
            .call(|store| {
                let mut switches = store.moderation();
                let locked = switches.setting(libretrv_store::ServerSetting::Locked)?;
                let motd = switches.setting(libretrv_store::ServerSetting::Motd)?;
                Ok::<_, StoreError>((locked.is_some(), motd))
            })
            .await
            .map_err(|error| StartError::StoreThread(error.to_string()))??;
        if locked {
            warn!("logins are locked to staff (trvctl server unlock opens them)");
        }
        let moderation = crate::moderation::Moderation::new(
            self.backups.clone(),
            db_path.clone(),
            locked,
            motd,
            self.address_days,
        );
        // The sign-up rules: trvd.yaml's, under what an admin switched (`auth.signup`).
        let switched = store
            .call(|store| store.auth().settings())
            .await
            .map_err(|error| StartError::StoreThread(error.to_string()))??;
        let sign_up = crate::identity::rules_with(self.auth.rules, &switched);
        notifier.status("starting: loading the worlds");
        let content = self
            .world_content
            .clone()
            .unwrap_or_else(tables::placeholder);
        let (content, data_texts) = crate::reload::data_at_start(content, self.data_dir.as_deref())
            .map_err(StartError::Invalid)?;
        let classes = self
            .class_numbering
            .clone()
            .unwrap_or_else(|| ClassNumbering::observed(&content.classes));
        // The hub entry's starter class makes classes owned. The binary's is `world.starter_class`,
        // so there classes are always owned; a test's entry may name none, which leaves every
        // class available.
        let starter_class = match entry.starter_class() {
            None => None,
            Some(wire) => Some(classes.class(wire).ok_or_else(|| {
                StartError::Invalid(
                    "the hub entry's starter class has no class in the class numbering".to_owned(),
                )
            })?),
        };
        if starter_class.is_some() {
            info!("classes are owned: a new player owns the starter class only");
        }
        // The store's class page: every class of the class table at the prices and in the order
        // of the store data's class_page row, the same for every player (crate::world::shop).
        let data = self.store_data.as_deref().unwrap_or(StoreData::builtin());
        let offer = data.class_page();
        let class_page = ClassPage::build(
            classes
                .iter()
                .filter_map(|(wire, class)| Some((wire, content.classes.get(class)?.key.as_str()))),
            CLASS_PAGE,
            offer,
        )
        .map_err(|error| StartError::Invalid(format!("the store's class page: {error}")))?;
        info!(
            classes = class_page.products().len(),
            credits = ?offer.credits,
            cubits = ?offer.cubits,
            order = ?offer.order,
            "the store sells the class page trvd builds from its class table: every class at the \
             class_page row's prices"
        );
        // The calendar's store sales beside the store data's (data/events.yaml `sales`).
        let sales = self.calendar.sale_rows(crate::tower::now_ms());
        let mut dated = std::borrow::Cow::Borrowed(data);
        if !sales.is_empty() {
            info!(
                sales = sales.len(),
                "the store's sales of the event calendar's years ahead"
            );
            dated.to_mut().sales.extend(sales);
        }
        let catalog = Catalog::load(class_page, &dated, &content, entry.players())
            .map_err(|error| StartError::Invalid(format!("the store's catalogue: {error}")))?;
        let catalog = Arc::new(catalog);
        let host_catalog = Arc::clone(&catalog);
        let contests = self.contests.then(|| {
            let refusal = crate::world::content::item_refusal(&content, entry.players());
            let boards = &content.leaderboards;
            Arc::new(Contests::load(boards, &content.claims, refusal))
        });
        // The live events: the entry's scheduledeventservice brought up to each entry, by which
        // event recipes craft (crate::world::content::live_events).
        let live_events = entry
            .service_component(crate::world::content::SCHEDULE_COMPONENT)
            .and_then(|body| EventSchedule::new(&body, &content.recipes, &content.stations));
        match &live_events {
            Some(_) => info!("the live events rotate from the hub entry's schedule"),
            None => info!("the hub entry has no event schedule that reads: no event is on"),
        }
        let live_events = live_events
            .map(|schedule| Arc::new(schedule.with_calendar(Arc::clone(&self.calendar))));
        if self.calendar.is_on() {
            info!(
                "the yearly event calendar adds its events, bonuses and invasions (data/events.yaml)"
            );
        }
        // Every player has health: the maximum the hub entry's players have (crate::world::host).
        let player_health = entry.player_health();
        let player_death = self.player_death;
        let void_rescue = self.void_rescue;
        let shed_on_rest = self.shed_on_rest;
        let chaos_forge_event = self.chaos_forge_event;
        let snap_back = self.snap_back;
        let email_opt_in = self.email_opt_in;
        let switches = self.switches.clone();
        // The entry's map columns give the hub its terrain and the cells block edits put back;
        // with streaming they are needed, without it they are used when they decode. They are
        // read into libretrv-world's model of them, which every column trvd sends comes from, and
        // each is encoded once ahead (crate::world::columns).
        let messages = entry.map_columns();
        let stubs = entry.map_stubs();
        // The hub's plots past the entry's spawn burst come with the captured columns.
        let entry = match &self.map_columns {
            Some(captured) if !captured.plots().is_empty() => {
                let (with, taken) = entry.with_plots(captured.plots());
                info!(
                    taken,
                    "the hub's plots past the entry's taken from world.map_columns"
                );
                Arc::new(with)
            }
            _ => entry,
        };
        let plots = entry.plots().to_vec();
        let mut hub_protection = None;
        let mut plaza_stamp: Option<libretrv_world::hub_plaza::PlazaStamp> = None;
        // The archive hub's ground is its kit's stamp, with no captured column under it.
        let archive = self.hub_plaza.as_ref().and_then(|plaza| plaza.archive);
        let map = if messages.is_empty() && self.map_stream.is_none() && archive.is_none() {
            None
        } else {
            let captured = self.map_columns.clone();
            let blocks = Arc::clone(&content);
            let beyond = self.map_beyond;
            let radius = self.map_stream.map(|settings| settings.radius);
            let plaza = self.hub_plaza.clone();
            let decorations = self.decorations.clone();
            let model = tokio::task::spawn_blocking(move || {
                let mut stamp = None;
                let mut model = match (beyond, archive) {
                    (beyond, Some(ground)) => {
                        let settings = match beyond {
                            MapBeyond::Generated(settings) => settings,
                            MapBeyond::Captured => libretrv_world::GenSettings::default(),
                        };
                        stamp = plaza.as_ref().and_then(HubPlaza::stamp);
                        let Some(kit) = &stamp else {
                            return Err(ColumnsError::Terrain("the hub kit does not stamp".into()));
                        };
                        HubModel::from_archive(kit, ground, settings)?
                            .with_hub_decorations(decorations.as_deref())
                    }
                    (MapBeyond::Captured, None) => {
                        let mut model = HubModel::from_entry(&messages)?;
                        if let Some(captured) = &captured {
                            model.add_captured(captured);
                        }
                        model
                    }
                    (MapBeyond::Generated(settings), None) => {
                        stamp = plaza.as_ref().and_then(HubPlaza::stamp);
                        HubModel::with_plaza(
                            &messages,
                            &stubs,
                            captured.as_deref(),
                            settings,
                            stamp.as_ref(),
                        )?
                        .with_hub_decorations(decorations.as_deref())
                    }
                };
                let released = model.clear_lots(&plots);
                info!(
                    plots = plots.len(),
                    lots_released = released,
                    "the hub's captured lots cleared: the entry's plots are trvd's, other lots \
                     plain terrain"
                );
                let (summary, protection) = (model.summary(), model.protection());
                let block_entities = model.block_entities();
                let terrain = model
                    .terrain(&blocks.blocks)
                    .map_err(|error| ColumnsError::Terrain(error.to_string()))?;
                let encoded = columns::warm(&terrain, radius)?;
                Ok::<_, ColumnsError>((
                    terrain,
                    block_entities,
                    summary,
                    protection,
                    encoded,
                    stamp,
                ))
            })
            .await
            .map_err(|error| StartError::StoreThread(error.to_string()))?;
            let model = model.map(
                |(terrain, block_entities, summary, protection, encoded, stamp)| {
                    plaza_stamp = stamp;
                    (terrain, block_entities, summary, protection, encoded)
                },
            );
            if let Ok((_, _, summary, _, _)) = &model {
                plaza_warnings(summary);
            }
            match (model, self.map_stream) {
                (Ok((terrain, block_entities, summary, protection, encoded)), Some(settings)) => {
                    if archive.is_some() {
                        info!(
                            %summary,
                            radius = settings.radius,
                            encoded,
                            "map streaming on: the hub kit stamped whole, generated ground \
                             behind it (world.hub: archive)"
                        );
                    } else if summary.plaza.is_some() {
                        info!(
                            %summary,
                            radius = settings.radius,
                            encoded,
                            "map streaming on: the hub's plaza as captured, generated ground \
                             behind it (world.map_beyond)"
                        );
                    } else {
                        info!(
                            %summary,
                            radius = settings.radius,
                            encoded,
                            "map streaming on: past the entry's columns, the captured columns \
                             where world.map_columns has them, flat ground elsewhere"
                        );
                    }
                    hub_protection = Some(protection);
                    Some(MapStream {
                        terrain,
                        block_entities,
                        settings: Some(settings),
                        objects: Vec::new(),
                    })
                }
                (Err(error), Some(_)) => return Err(error.into()),
                (Ok((terrain, block_entities, summary, protection, encoded)), None) => {
                    if archive.is_some() {
                        info!(
                            %summary,
                            encoded,
                            "the hub's terrain is its kit stamped whole and generated ground \
                             behind it (map streaming off)"
                        );
                    } else if summary.plaza.is_some() {
                        info!(
                            %summary,
                            encoded,
                            "the hub's terrain is its plaza as captured and generated ground \
                             behind it (map streaming off)"
                        );
                    } else {
                        info!(
                            %summary,
                            encoded,
                            "the hub's terrain is the entry's map columns (map streaming off)"
                        );
                    }
                    hub_protection = Some(protection);
                    Some(MapStream {
                        terrain,
                        block_entities,
                        settings: None,
                        objects: Vec::new(),
                    })
                }
                (Err(error), None) => {
                    info!(
                        %error,
                        "the entry's map columns are not used: the hub's terrain stays flat, and \
                         block edits put back what libretrv-world holds"
                    );
                    None
                }
            }
        };
        // The golden thread's hub NPCs the entry lacks (data/golden_thread.yaml `hub_npcs`), on
        // the floor the hub serves, before the ids are counted.
        let npcs = &libretrv_world::golden_thread::ThreadData::builtin().hub_npcs;
        let stand = map.as_ref().map(|map| columns::npc_stand(&map.terrain));
        let (with, added) = entry.with_npcs(npcs, |at| {
            stand
                .as_ref()
                .map_or_else(|| crate::world::content::as_placed(at), |stand| stand(at))
        });
        if added > 0 {
            info!(
                added,
                "the golden thread's hub NPCs the entry lacks spawn in the hub"
            );
        }
        drop(stand);
        // A stand-in's spawns without the requirements the client tests on its own
        // (data/golden_thread.yaml `stand_ins`).
        let mut with = with;
        for row in &libretrv_world::golden_thread::ThreadData::builtin().stand_ins {
            let (open, opened) = with.with_requirements_open(&row.npc);
            if opened == 0 && archive.is_none() {
                warn!(
                    npc = row.npc,
                    "the hub holds no spawn of a stand-in it can open; the client may hide it"
                );
            }
            with = open;
        }
        let entry = Arc::new(with);
        let geode = match self.geode_hub.clone() {
            Some(geode) => Some(geode_ground(geode, Arc::clone(&content), self.map_stream).await?),
            None => None,
        };
        let world_content = Arc::clone(&content);
        // libretrv-world's one counter of every entity id trvd hands out. The players' and their
        // embedded entities' come at the world login, from this clone. The placed objects', the
        // mobs' and a class switch's new entities' come through the world host's registry, on
        // the store thread. Above every id the hub's and the geode hub's entries name.
        let geode_ids = geode
            .as_ref()
            .map_or(0, |geode| geode.entry.highest_entity_id());
        let highest = entry.highest_entity_id().max(geode_ids);
        let entity_ids = EntityIds::new(highest.saturating_add(1));
        let host_ids = entity_ids.clone();
        let admins: Vec<AccountId> = self.chat_accounts.clone();
        // The mobs' births are built with the catalog `!spawn` checks (crate::world::host).
        let host_mobs = self.mobs.clone();
        // The players see each other as the hub entry builds them (crate::world::host).
        // On the plaza blueprint the entry's spawns stand on its markers or its floor, and the
        // markers no spawn took are the hub's objects (libretrv_world::hub_plaza).
        let mut map = map;
        let entry = match (map.as_mut(), &plaza_stamp, &self.hub_plaza) {
            (Some(map), Some(stamp), Some(plaza)) => {
                let (on, placement) =
                    columns::stand_on_plaza(&entry, stamp, &map.terrain, &plaza.known);
                info!(
                    blueprint = stamp.name(),
                    %placement,
                    "the hub's plaza is the blueprint: the entry's spawns stand on it"
                );
                if !placement.spawn_stands {
                    warn!(
                        "the hub entry's spawn point does not stand on the plaza blueprint's floor"
                    );
                }
                map.objects = placement.objects;
                Arc::new(on)
            }
            _ => entry,
        };
        // Generated ground behind the plaza replaces the captured ground there, so the entry's
        // entities standing on it are left out, but for the capture
        // thread's hub NPCs, which stand on the generated floor.
        let entry = match map
            .as_ref()
            .and_then(|map| Some((map, plaza_origins(&map.terrain)?)))
        {
            Some((map, plaza)) => {
                let stand = columns::npc_stand(&map.terrain);
                let spared =
                    |path: &str| npcs.iter().any(|npc| npc.prefab.eq_ignore_ascii_case(path));
                let (kept, left_out) = entry.without_spawns_outside(
                    |origin| plaza.contains(&origin),
                    spared,
                    |at| stand(at).0,
                );
                if left_out > 0 {
                    info!(
                        left_out,
                        "the hub entry's entities behind the plaza are left out: generated \
                         ground replaces theirs"
                    );
                }
                Arc::new(kept)
            }
            None => entry,
        };
        // Captured gardens stand in lots trvd serves empty.
        let upkeep = |path: &str| content.plants.upkeep(path).is_some();
        let (kept, left_out) = entry.without_lot_gardens(upkeep);
        if left_out > 0 {
            info!(
                left_out,
                "the hub entry's gardens in emptied lots are left out"
            );
        }
        let entry = Arc::new(kept);
        let host_entry = Arc::clone(&entry);
        let stream_pacing = self.stream_pacing;
        // The adventure worlds' columns take the hub's model's fixed parts, blank ones
        // without it.
        let adventure = AdventureGrounds {
            template: map
                .as_ref()
                .and_then(|map| map.terrain.set())
                .map_or_else(ShellTemplate::blank, |set| set.template().clone()),
            decorations: self.decorations.clone().unwrap_or_default(),
            dungeons: self.dungeons.clone().unwrap_or_default(),
            tower: self.tower.clone(),
            arrival: self.sky_arrival.clone().map(|kit| {
                let source: Arc<dyn libretrv_world::dungeons::PieceSource> =
                    Arc::new(libretrv_world::dungeons::FilePieces::new(
                        libretrv_content::dungeon::KitLimits::DEFAULT,
                    ));
                (kit, source)
            }),
            marker: self.sky_marker.clone(),
            shrines: self.spawn_shrines.clone(),
            delve_rooms: self.delve_rooms.clone(),
            cave_kits: self.cave_kits.clone(),
            geode_caves: self.geode_caves,
            adventure2: self.adventure2.clone(),
            calendar: Arc::clone(&self.calendar),
            stream: self.adventure_stream,
            ore_scale: self.ore_scale,
            column_level: self.column_level,
            pool: Some(ground_pool()?),
            geode: geode.clone(),
        };
        info!("other players see each player's built entity, less what only its owner gets");
        let (tower_asks, asked) = tokio::sync::mpsc::unbounded_channel();
        let (delve_desk, delves_asked) =
            crate::delves::Desk::new(self.delves, Arc::clone(&self.gateway_kinds));
        let delve_sign = delve_desk.sign_link();
        let (trips, trips_asked) = tokio::sync::mpsc::unbounded_channel();
        let (club_posts, club_posts_asked) = tokio::sync::mpsc::unbounded_channel();
        let (club_news, club_news_heard) = tokio::sync::mpsc::unbounded_channel();
        let (shouts, shouts_heard) = crate::broadcasts::Shouts::new();
        let host_tower = self.tower.clone();
        let world_lifetime = self.world_lifetime;
        let world_idle_stop = self.world_idle_stop;
        let keep_ready = self.keep_ready;
        let served = libretrv_world::ServedWorlds::default();
        // Once, so its warnings are logged once. The coin games run only on the archive's maps.
        let minigames = self.minigame_archive.as_ref().map(|root| {
            let data = crate::world::content::MinigamesData::builtin();
            let made = crate::world::content::Minigames::new(
                data,
                root,
                &content.challenges,
                // The coin games' events at the start (a restart takes the calendar's new).
                &self.calendar.live_at(crate::tower::now_ms()),
            );
            Arc::new(made)
        });
        let plays = |key: &str| minigames.as_ref().is_some_and(|games| games.plays(key));
        let data = crate::world::content::ChallengesData::builtin();
        let schedule = Arc::new(crate::world::content::Schedule::new(
            data,
            &content.challenges,
            &content.claims,
            &plays,
        ));
        let challenge_override: Arc<Mutex<crate::world::content::Override>> = Arc::default();
        let pvp_open: Arc<Mutex<Option<crate::world::host::OpenMatch>>> = Arc::default();
        let telemetry = Telemetry::new(self.telemetry.clone(), self.build_profile.clone());
        // The live clubs, one book for the club service and every world host (crate::clubs).
        let club_data = content.data.clubs().clone();
        let mut book = store
            .call(move |store| libretrv_world::clubs::Book::load(store, club_data))
            .await
            .map_err(|error| StartError::StoreThread(error.to_string()))??;
        book.set_levels(content.club_levels.clone());
        let clubs: libretrv_world::clubs::SharedClubs = Arc::new(std::sync::RwLock::new(book));
        let recipe = HostRecipe {
            content,
            entry: host_entry,
            classes,
            map,
            adventure,
            starter_class,
            ids: host_ids,
            lifetime: world_lifetime,
            stream_pacing,
            relaying: self.relaying,
            player_health,
            player_death,
            void_rescue,
            shed_on_rest,
            chaos_forge_event,
            snap_back,
            email_opt_in,
            switches,
            contests,
            admins,
            catalog: host_catalog,
            mobs: host_mobs,
            tower: host_tower.map(|tower| (tower, tower_asks)),
            trips,
            club_news,
            shouts,
            logs: libretrv_world::deconstruct::SharedLogs::default(),
            served: served.clone(),
            clubs: Arc::clone(&clubs),
            club_posts,
            schedule: Arc::clone(&schedule),
            challenge_override: Arc::clone(&challenge_override),
            pvp_open: Arc::clone(&pvp_open),
            live_events,
            minigames: minigames.clone(),
            telemetry: Arc::clone(&telemetry),
            delve_sign,
            delves: delve_desk.link(),
        };
        let checkpoints = db_path.clone();
        let threads = WorldThreads::new(db_path, recipe.clone());
        let threaded = threads.threaded();
        let (worlds, column_world, hub) = store
            .start_worlds(move |store| {
                let mut host = recipe.build(store)?;
                host.prune_board_scores(store);
                // Before anyone joins: what store migration 18 left, and the store costumes'
                // pieces their owners lack (world::host's collections).
                host.settle_collections(store);
                host.settle_costume_pieces(store);
                let now = crate::travel::unix_now();
                // Nobody is in them: the overflow worlds of the last run go (crate::travel).
                host.drop_overflow_worlds(store);
                host.restore_hub_name(store, now);
                // Each world loads on its own thread after this, its entry's columns encoded
                // there.
                let mut worlds = host.load_all(store, !threaded)?;
                // Nobody is in a world yet: an expired hub is made anew, the expired worlds go
                // before they take a port.
                match host.serve_new_hub(store, now) {
                    Ok(Some(hub)) => worlds.push(hub),
                    Ok(None) => {}
                    Err(error) => warn!(%error, "the expired hub could not be made anew"),
                }
                let ended = host.end_expired_worlds(store, now, &BTreeSet::new());
                worlds.retain(|hosted| !ended.contains(&hosted.world.id));
                let column_world = host.column_world();
                let hub = host.registry().hub();
                // The store thread's host keeps what concerns no served world.
                if threaded {
                    host.unload_all(store);
                }
                Ok::<_, WorldError>((host, (worlds, column_world, hub)))
            })
            .await
            .map_err(|error| StartError::StoreThread(error.to_string()))??;
        if let (Some((_, on)), Some(protection)) = (&column_world, &hub_protection) {
            info!(
                %protection,
                on,
                "the hub's official protection (trvctl world protection switches it)"
            );
        }
        if self.world_port_base != 0
            && worlds.len() > usize::from(u16::MAX - self.world_port_base) + 1
        {
            return Err(StartError::TooManyWorlds {
                worlds: worlds.len(),
                base: self.world_port_base,
            });
        }
        let chat_accounts = ChatAccounts::new(self.chat_accounts.iter().copied());
        if !chat_accounts.is_empty() {
            report_chat_accounts(&store, &chat_accounts).await;
            if self.mobs.is_none() {
                info!(
                    "no mobs to spawn: !spawn answers that it needs the game's files \
                     (world.content: install)"
                );
            }
        }

        notifier.status("starting: binding listeners");
        let bind_admin = |socket: &Option<AdminSocket>| match socket {
            None => Ok(None),
            Some(admin) => libretrv_admin::bind_admin_socket(&admin.path, admin.group)
                .map(Some)
                .map_err(|source| StartError::Admin {
                    path: admin.path.clone(),
                    source,
                }),
        };
        let admin_listener = bind_admin(&self.admin)?;
        let mod_listener = bind_admin(&self.moderator)?;
        let mut as_listeners = Vec::with_capacity(self.as_addrs.len());
        for addr in &self.as_addrs {
            let bind_error = |source| StartError::Bind {
                addr: *addr,
                source,
            };
            let listener = TcpListener::bind(addr).await.map_err(bind_error)?;
            let bound = listener.local_addr().map_err(bind_error)?;
            as_listeners.push((listener, bound));
        }
        let mut auth_listeners = Vec::with_capacity(self.auth_addrs.len());
        for addr in &self.auth_addrs {
            let bind_error = |source| StartError::Bind {
                addr: *addr,
                source,
            };
            let listener = TcpListener::bind(addr).await.map_err(bind_error)?;
            let bound = listener.local_addr().map_err(bind_error)?;
            auth_listeners.push((listener, bound));
        }
        let mut metrics_listeners = Vec::with_capacity(self.metrics_addrs.len());
        for addr in &self.metrics_addrs {
            let bind_error = |source| StartError::Bind {
                addr: *addr,
                source,
            };
            let listener = TcpListener::bind(addr).await.map_err(bind_error)?;
            let bound = listener.local_addr().map_err(bind_error)?;
            metrics_listeners.push((listener, bound));
        }
        let world_net = WorldNet {
            ips: self.world_ips.clone(),
            port_base: self.world_port_base,
            public_address: self.public_world_address.clone(),
        };
        let manager = WorldManager::new(world_net, served);
        // Each world loads on its thread, all at once.
        let loads = worlds.into_iter().map(|hosted| {
            let threads = &threads;
            let store = &store;
            async move {
                if hosted.spawn.is_none() || !threads.threaded() {
                    return (hosted, Some(WorldThread::on_store(store)));
                }
                let (id, marked) = (hosted.world.id, Some(hosted.world.id) == hub);
                match threads
                    .make(store, move |store, host| host.serve_world(store, id, marked))
                    .await
                {
                    Ok((loaded, thread)) => (loaded, Some(thread)),
                    Err(error) => {
                        error!(world = %id, %error, "the world cannot be loaded on its thread and is not served");
                        (hosted, None)
                    }
                }
            }
        });
        let loaded = futures::future::join_all(loads).await;
        let mut bound_worlds = Vec::with_capacity(loaded.len());
        for (slot, (hosted, thread)) in loaded.into_iter().enumerate() {
            let slot = u16::try_from(slot).unwrap_or(u16::MAX);
            // A world that could not be loaded keeps its slot, so the others keep their ports.
            let (Some(spawn), Some(thread)) = (hosted.spawn, thread) else {
                manager.reserve(slot);
                continue;
            };
            let bound = manager.bind(slot).await?;
            bound_worlds.push((hosted, spawn, slot, bound, thread));
        }

        let daemon_uid = libretrv_admin::access::current_euid().unwrap_or(u32::MAX);
        let resp2_constant = Token::positive_i63()
            .map_err(|error| StartError::Invalid(format!("no session value: {error}")))?;
        let traffic = Arc::new(Traffic::new(self.budget, self.traffic_file.clone()));
        let shutdown = CancellationToken::new();
        let shared = Arc::new(Shared {
            conn: ConnSettings {
                keys: crate::reload::Live::new(self.keys.clone()),
                max_client_frame: self.limits.max_client_frame,
                max_login_frame: self.limits.max_login_frame,
                max_anomalies: self.limits.max_anomalies,
                send_timeout: send_timeout(&self.timeouts),
                traffic: Some(Arc::clone(&traffic)),
                shutdown: shutdown.clone(),
                held_answer: self.timeouts.hold_answer,
            },
            relaying: self.relaying,
            traffic,
            version_check: crate::reload::Live::new(self.version_check.clone()),
            build_profile: self.build_profile.clone(),
            reload: crate::reload::Reloader::new(
                self.reload_from,
                self.data_dir.clone(),
                data_texts,
                self.item_log_days,
            ),
            resp2_constant,
            store,
            threads,
            registry: Registry::new(Arc::clone(&notifier)),
            pending: PendingLogins::new(self.limits.pending_logins),
            sign_up: Mutex::new(sign_up),
            kx_recent: crate::net::PerAddress::new(
                Duration::from_secs(60),
                crate::kx::EXCHANGES_PER_MINUTE,
            ),
            auth: self.auth,
            worlds: manager,
            acl: Acl::new(self.allowed_cidrs.clone()),
            limiter: ConnLimiter::new(self.limits.connections_per_ip),
            timeouts: self.timeouts,
            chat_accounts,
            chat_moderators: self.chat_moderators.iter().copied().collect(),
            chat_limits: self.limits.chat,
            queue: Arc::new(crate::queue::LoginQueue::new(self.limits.max_players)),
            world_players: self.limits.world_players,
            mobs: self.mobs.clone(),
            catalog,
            blueprints: self.blueprints.clone(),
            tower: self.tower.clone().map(crate::tower::Desk::new),
            delves: delve_desk,
            clubs: crate::clubs::Clubs::new(clubs),
            puppets: crate::world::puppets::Puppets::default(),
            bench: crate::world::bench::Bench::default(),
            counted: Counted::default(),
            telemetry,
            hub_entry: entry,
            geode_entry: geode.map(|geode| geode.entry),
            caves: crate::world::host::geode::travel::CaveBook::default(),
            notifier: Arc::clone(&notifier),
            tracker: TaskTracker::new(),
            shutdown,
            fatal: CancellationToken::new(),
            failure: Mutex::new(None),
            started: Instant::now(),
            daemon_uid,
            world_content: crate::reload::Live::shared(world_content),
            hub_columns: column_world.is_some(),
            map_deflate: self.map_deflate,
            world_lifetime,
            adventure2: self.adventure2.clone(),
            world_idle_stop,
            keep_ready,
            calendar: Arc::clone(&self.calendar),
            minigames,
            schedule,
            challenge_override,
            open_minigame: Mutex::new(None),
            pvp_open,
            assignments: Mutex::new(std::collections::HashMap::new()),
            left_worlds: Mutex::new(std::collections::HashMap::new()),
            next_conn: AtomicU64::new(1),
            entity_ids,
            engine_abilities: std::sync::OnceLock::new(),
            moderation,
        });
        // The addresses an admin denied, before any connection is taken.
        if let Err(error) = crate::moderation::load_denied(&shared).await {
            warn!(%error, "the address deny list was not read; it is empty until an admin changes it");
        }

        let mut as_addrs = Vec::with_capacity(as_listeners.len());
        for (listener, addr) in as_listeners {
            as_addrs.push(addr);
            let stop = shared.shutdown.clone();
            spawn_accept(&shared, listener, "as", stop, crate::auth::serve);
        }
        let mut auth_addrs = Vec::with_capacity(auth_listeners.len());
        for (listener, addr) in auth_listeners {
            auth_addrs.push(addr);
            crate::web::serve(&shared, listener);
        }
        let mut metrics_addrs = Vec::with_capacity(metrics_listeners.len());
        for (listener, addr) in metrics_listeners {
            metrics_addrs.push(addr);
            crate::operations::serve_metrics(&shared, listener);
        }
        crate::reload::serve(&shared);
        crate::operations::serve(&shared);
        for (hosted, spawn, slot, bound, thread) in bound_worlds {
            shared
                .worlds
                .start(&shared, hosted, spawn, slot, bound, thread);
        }
        crate::travel::watch_worlds(&shared);
        crate::tower::serve(&shared, asked);
        crate::delves::serve(&shared, delves_asked);
        crate::travel::serve_trips(&shared, trips_asked);
        crate::clubs::serve_posts(&shared, club_posts_asked);
        crate::clubs::serve_fixture_news(&shared, club_news_heard);
        crate::club_hq::serve(&shared);
        crate::broadcasts::serve(&shared, shouts_heard);
        crate::telemetry::serve(&shared);
        crate::traffic::serve(&shared);
        crate::moderation::serve_backups(&shared);
        crate::moderation::serve_address_pruning(&shared);
        if let Some(path) = checkpoints.filter(|_| threaded) {
            crate::world_threads::serve_checkpoints(&shared, path);
        }

        let admin_group = self.admin.as_ref().and_then(|admin| admin.group);
        let serve_admin = |socket: Option<AdminSocket>, listener, policy| match (socket, listener) {
            (Some(socket), Some(listener)) => {
                let backend = Arc::new(Backend::new(Arc::clone(&shared)));
                let stop = shared.shutdown.clone();
                let serve = libretrv_admin::serve(listener, backend, policy, async move {
                    stop.cancelled().await;
                });
                let task = tokio::spawn(watch_admin(serve, Arc::clone(&shared)));
                (Some(socket.path), Some(task))
            }
            _ => (None, None),
        };
        let (admin_path, admin_task) = serve_admin(
            self.admin,
            admin_listener,
            AccessPolicy::new(daemon_uid, admin_group),
        );
        let mod_group = self.moderator.as_ref().and_then(|socket| socket.group);
        let (mod_path, mod_task) = serve_admin(
            self.moderator,
            mod_listener,
            AccessPolicy::moderators(daemon_uid, admin_group, mod_group),
        );

        let worlds = shared.worlds.all();
        let summary = format!(
            "ready: AS on {}, {} world instance(s){}",
            join(&as_addrs),
            worlds.len(),
            shared
                .worlds
                .hub()
                .map(|hub| format!(", hub on port {}", hub.port))
                .unwrap_or_default()
        );
        info!(
            as_addrs = %join(&as_addrs),
            auth_addrs = %join(&auth_addrs),
            worlds = worlds.len(),
            admin = %admin_path.as_deref().map_or_else(|| "-".to_owned(), |p| p.display().to_string()),
            "trvd ready"
        );
        notifier.ready();
        notifier.status(&summary);
        Ok(RunningServer {
            shared,
            as_addrs,
            auth_addrs,
            metrics_addrs,
            admin_path,
            admin_task,
            mod_path,
            mod_task,
            store_actor: Some(actor),
        })
    }
}

/// The geode hub's ground (`world.geode_hub`): its entry's columns and the captured ones past
/// them, flat ground beyond, as the hub's with `world.map_beyond: captured`. The spawn is where
/// its respawn rule puts a player ([`HubModel::terrain_at`]). Each column is encoded once ahead,
/// and streamed as the hub's when `stream` is on. Logged by counts only.
async fn geode_ground(
    geode: GeodeHub,
    content: Arc<WorldContent>,
    stream: Option<MapStreamSettings>,
) -> Result<GeodeGround, StartError> {
    let GeodeHub { entry, map_columns } = geode;
    let messages = entry.map_columns();
    let spawn = entry.respawn_point();
    let made = tokio::task::spawn_blocking(move || {
        let mut model = HubModel::from_entry(&messages)?;
        if let Some(captured) = &map_columns {
            model.add_captured(captured);
        }
        let (summary, block_entities) = (model.summary(), model.block_entities());
        let terrain = model
            .terrain_at(&content.blocks, spawn)
            .map_err(|error| ColumnsError::Terrain(error.to_string()))?;
        let encoded = columns::warm(&terrain, stream.map(|settings| settings.radius))?;
        Ok::<_, ColumnsError>((terrain, block_entities, summary, encoded))
    });
    let (terrain, block_entities, summary, encoded) = made
        .await
        .map_err(|error| StartError::StoreThread(error.to_string()))??;
    let bounds = columns::extent(&terrain).ok_or_else(|| {
        StartError::Invalid("the geode hub's entry sends no map column".to_owned())
    })?;
    if spawn.is_none() {
        warn!(
            "the geode hub's entry holds no respawn point: its players appear on the top block \
             at the middle of its entry's columns"
        );
    }
    info!(
        %summary,
        encoded,
        streamed = stream.is_some(),
        "the geode hub is served from world.geode_hub: its entry's columns and the captured ones, \
         flat ground beyond, every block protected"
    );
    let map = MapStream {
        terrain,
        block_entities,
        settings: stream,
        objects: Vec::new(),
    };
    Ok(GeodeGround { entry, map, bounds })
}

fn join(addrs: &[SocketAddr]) -> String {
    addrs
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Resolves a group name in `/etc/group`.
fn resolve_group(name: &str) -> io::Result<u32> {
    libretrv_admin::access::group_id_by_name(name)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("admin.group: no group named {name:?} (create it with deploy/sysusers.d)"),
        )
    })
}

/// The threads that make the worlds' generated ground ahead of their streams
/// ([`libretrv_world::ground_pool`]): half the machine's CPU threads, the world threads and the
/// connections taking the rest.
fn ground_pool() -> Result<Arc<libretrv_world::ground_pool::GroundPool>, StartError> {
    let cpus = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    libretrv_world::ground_pool::GroundPool::new(cpus / 2)
        .map_err(|error| StartError::StoreThread(format!("the ground threads: {error}")))
}

/// Startup work in the store: apply first imports left staged by an interrupted run
/// for accounts that are allowed, which the store does not check.
fn prepare_store(store: &mut Store) -> Result<(), StoreError> {
    // Of a load test trvd did not outlive (`crate::world::bench`).
    store.wipe_bench_accounts()?;
    for account in store.accounts().list()? {
        if account.import_state == ImportState::Staged(ImportKind::First) {
            if !account.allowed {
                info!(
                    account = %account.id,
                    "a first import staged for a denied account stays staged until the account \
                     is allowed again"
                );
                continue;
            }
            match store.import().apply_first(Actor::server(), account.id) {
                Ok(report) => {
                    info!(account = %account.id, %report, "applied a first import left staged");
                }
                Err(error) => {
                    error!(account = %account.id, %error, "could not apply a staged first import");
                }
            }
        }
    }
    Ok(())
}

/// Logs who may give chat commands, and warns about each listed account the store does not hold
/// or does not allow (a typo in `admin.chat_accounts`, or an account denied since).
async fn report_chat_accounts(store: &StoreHandle, accounts: &ChatAccounts) {
    let ids: Vec<AccountId> = accounts.ids().collect();
    let list = ids
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    info!(accounts = %list, "chat commands are on for these local accounts (admin.chat_accounts)");
    let unusable = store
        .call(move |store| {
            ids.into_iter()
                .filter(
                    |&id| !matches!(store.accounts().get(id), Ok(Some(account)) if account.allowed),
                )
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
    for account in unusable {
        warn!(
            %account,
            "admin.chat_accounts lists an account the store does not hold or does not allow; \
             `trvctl account list` shows the local ids"
        );
    }
}

/// Runs the admin endpoint and watches it: when it stops while trvd is not shutting down,
/// the failure is logged and trvd shuts down.
async fn watch_admin(
    serve: impl Future<Output = io::Result<()>>,
    shared: Arc<Shared>,
) -> io::Result<()> {
    let result = serve.await;
    if !shared.shutdown.is_cancelled() {
        let reason = match &result {
            Ok(()) => "it returned".to_owned(),
            Err(error) => error.to_string(),
        };
        error!(
            %reason,
            "the admin endpoint stopped while trvd runs; shutting down so that systemd restarts trvd"
        );
        *lock(&shared.failure) = Some(format!("the admin endpoint stopped: {reason}"));
        shared.fatal.cancel();
    }
    result
}

/// State every task shares.
pub(crate) struct Shared {
    pub(crate) conn: ConnSettings,
    /// How movement is relayed and world events handed out (`network`; `crate::world::host`).
    pub(crate) relaying: Relaying,
    /// The byte and link accounting (`crate::traffic`, `trvctl net`).
    pub(crate) traffic: Arc<Traffic>,
    /// The version check clients must send, which a client patch may change (`crate::reload`).
    pub(crate) version_check: crate::reload::Live<String>,
    pub(crate) build_profile: Option<String>,
    /// What `server.reload` reads again (`crate::reload`).
    pub(crate) reload: crate::reload::Reloader,
    /// `AUTH_RESP2` field 2, one value per process ([`crate::protocol::auth_resp2`]).
    pub(crate) resp2_constant: Token,
    pub(crate) store: StoreHandle,
    /// How worlds get their threads (`crate::world_threads`).
    pub(crate) threads: WorldThreads,
    pub(crate) registry: Registry,
    pub(crate) pending: PendingLogins,
    /// Who may log in and how (`auth`, [`crate::identity`]).
    pub(crate) auth: crate::identity::AuthSettings,
    /// The sign-up rules in force ([`Shared::sign_up_rules`]).
    sign_up: Mutex<crate::identity::SignUpRules>,
    /// The key exchanges each address ran in the last minute (`crate::kx`).
    pub(crate) kx_recent: crate::net::PerAddress,
    pub(crate) worlds: WorldManager,
    pub(crate) acl: Acl,
    pub(crate) limiter: ConnLimiter,
    pub(crate) timeouts: Timeouts,
    /// The accounts whose `!` chat lines are commands (`crate::chat`).
    pub(crate) chat_accounts: ChatAccounts,
    /// The accounts whose `!` lines are moderation commands alone (`admin.moderators`;
    /// `crate::chat_moderation`).
    pub(crate) chat_moderators: std::collections::BTreeSet<AccountId>,
    /// The length and pace of the chat lines a session may send (`limits.chat_*`).
    pub(crate) chat_limits: ChatLimits,
    /// The login queue past `limits.max_players` (`crate::queue`).
    pub(crate) queue: Arc<crate::queue::LoginQueue>,
    /// The most players in one hub, adventure world or Sky Realm (`limits.world_players`,
    /// `crate::travel`).
    pub(crate) world_players: Option<usize>,
    /// The mobs `!spawn` brings into being (`crate::chat`).
    pub(crate) mobs: Option<Arc<MobCatalog>>,
    /// The store's catalogue, its class page among it (`crate::world::shop`).
    pub(crate) catalog: Arc<Catalog>,
    /// The blueprints `!stamp` places (`crate::world::stamp`).
    pub(crate) blueprints: Option<Arc<Blueprints>>,
    /// The Shadow Tower trvd serves (`crate::tower`).
    pub(crate) tower: Option<crate::tower::Desk>,
    /// The Delves' desk (`crate::delves`).
    pub(crate) delves: crate::delves::Desk,
    /// The clubs and their requests (`crate::clubs`).
    pub(crate) clubs: crate::clubs::Clubs,
    /// Players trvd runs itself, for tests (`crate::world::puppets`).
    pub(crate) puppets: crate::world::puppets::Puppets,
    /// The load test (`crate::world::bench`).
    pub(crate) bench: crate::world::bench::Bench,
    /// What the connections count for `server.metrics`.
    pub(crate) counted: Counted,
    /// What trvd records of the client's calls, its issues and its use (`crate::telemetry`).
    pub(crate) telemetry: Arc<Telemetry>,
    /// What a player entering a world gets, and the players trvd builds into it
    /// (`crate::world::game`, `crate::world::mapdata`).
    pub(crate) hub_entry: Arc<HubEntry>,
    /// What a player entering the geode hub gets, when trvd serves it (`world.geode_hub`,
    /// `crate::travel`).
    pub(crate) geode_entry: Option<Arc<HubEntry>>,
    /// trvd's cave worlds beside their instances (`crate::world::host::geode::travel`).
    pub(crate) caves: crate::world::host::geode::travel::CaveBook,
    pub(crate) notifier: Arc<dyn Notifier>,
    pub(crate) tracker: TaskTracker,
    pub(crate) shutdown: CancellationToken,
    /// Cancelled when trvd cannot go on (the admin endpoint stopped); `run_until` then stops.
    pub(crate) fatal: CancellationToken,
    /// Why `fatal` was cancelled.
    pub(crate) failure: Mutex<Option<String>>,
    pub(crate) started: Instant,
    /// trvd's own uid, reported for audit rows the server wrote.
    pub(crate) daemon_uid: u32,
    /// The block palette, object items and class table the worlds run with.
    /// The worlds' content, whose data a reload may change (`crate::reload`).
    pub(crate) world_content: crate::reload::Live<WorldContent>,
    /// Whether the hubs' terrain is the entry's map columns: their map-data connections ask the
    /// world host for the entry's map data (`crate::world::host::WorldHost::entry_map_data`),
    /// whose columns go out in the variant the hub's protection switch puts in force.
    pub(crate) hub_columns: bool,
    /// Whether the map-data frames after the entry go compressed (`world.map_deflate`,
    /// `crate::world::mapdata`).
    pub(crate) map_deflate: bool,
    /// How long a hub or an adventure world lives (`world.lifetime`; [`crate::travel`]).
    pub(crate) world_lifetime: Option<Duration>,
    /// The adventure2 worlds whose atlas items and placed portals lead in (`world.everdark`,
    /// `world.drowned`, `world.skylands`; [`crate::travel`]).
    pub(crate) adventure2: Vec<libretrv_world::worlds::WorldKey>,
    /// How long an adventure world, the Sky Realm or the lobby may stay empty before it stops
    /// (`world.idle_stop`; [`crate::travel::end_idle_worlds`]).
    pub(crate) world_idle_stop: Option<Duration>,
    /// How many worlds are kept ready for their next visitors (`world.keep_ready`;
    /// `crate::travel::ready`).
    pub(crate) keep_ready: usize,
    /// The event calendar (`world.calendar`, `world.live_events`, `world.bonuses`): the live
    /// events in force in the zones of the adventure worlds made
    /// (`libretrv_world::worlds::Recipe::with_events`), and their invasions.
    pub(crate) calendar: Arc<crate::world::content::Calendar>,
    /// The coin games trvd plays, `None` without the dungeon archive, the hourly schedule and the
    /// admin's hold on it, which the hub portal's way in reads, and the game whose lobby takes the
    /// next player (`crate::travel`).
    pub(crate) minigames: Option<Arc<crate::world::content::Minigames>>,
    pub(crate) schedule: Arc<crate::world::content::Schedule>,
    pub(crate) challenge_override: Arc<Mutex<crate::world::content::Override>>,
    pub(crate) open_minigame: Mutex<Option<WorldId>>,
    /// The PvP match whose lobby the hub's portal leads to, one cell for every host
    /// (`crate::world::host::pvp`).
    pub(crate) pvp_open: Arc<Mutex<Option<crate::world::host::OpenMatch>>>,
    /// The worlds `world.assign` sends accounts' logins to, in memory only
    /// ([`Shared::assigned`]).
    assignments: Mutex<std::collections::HashMap<AccountId, WorldId>>,
    /// The world each account's player left at its last unclean end, where its next login within
    /// [`RETURN_WINDOW`] goes ([`Shared::left_world`]); in memory only.
    left_worlds: Mutex<std::collections::HashMap<AccountId, LeftWorld>>,
    next_conn: AtomicU64,
    entity_ids: EntityIds,
    /// Bans, the lock, the message of the day, the countdown and backups (`crate::moderation`).
    pub(crate) moderation: crate::moderation::Moderation,
    /// The abilities the engine runs, of [`Shared::world_content`]: one for every connection
    /// ([`Shared::engine_abilities`]).
    engine_abilities: std::sync::OnceLock<Arc<crate::world::actions::EngineAbilities>>,
}

/// How long after an unclean end (no `AUTH_LOGOUT`) a login goes back to the world the player
/// left: 10 minutes. On the official server a re-login 17 s after a crash went back to the
/// adventure world the player had left.
pub(crate) const RETURN_WINDOW: Duration = Duration::from_secs(600);

/// The world a player left at an unclean end ([`Shared::left_world`]).
#[derive(Debug, Clone, Copy)]
struct LeftWorld {
    world: WorldId,
    at: Option<[f32; 3]>,
    left: Instant,
}

/// Whether a login goes back to a world of `kind` its player left at an unclean end. Yes for a
/// world served again as it was: an adventure world, the Sky Realm, a tutorial world, the lobby
/// or the geode hub; and for a delve, which takes its members until it closes. No for the hub
/// (where a login goes anyway), a run's or a coin game's (gone with their players) or a club's
/// (its own admission).
fn returns_to(kind: WorldKind) -> bool {
    matches!(
        kind,
        WorldKind::Adventure
            | WorldKind::SkyRealm
            | WorldKind::Tutorial
            | WorldKind::TowerLobby
            | WorldKind::GeodeHub
            | WorldKind::Delve
    )
}

/// Where a login goes ([`Shared::assigned`]): the world and, back in a world left at an unclean
/// end, where in it.
pub(crate) struct LoginWorld {
    pub(crate) instance: Arc<crate::world::Instance>,
    pub(crate) arrival: Option<[f32; 3]>,
}

/// What the connections count for `server.metrics`, each on its own task.
#[derive(Debug, Default)]
pub(crate) struct Counted {
    /// Movement ticks a connection did not queue, with `TICKS_IN_FLIGHT` of its own waiting.
    pub(crate) ticks_dropped: AtomicU64,
    /// Action relays a connection did not queue, with `RELAYS_IN_FLIGHT` of its own waiting.
    pub(crate) relays_dropped: AtomicU64,
    /// Map-data pings the clients echoed ...
    pub(crate) map_echoes: AtomicU64,
    /// ... and the total of their round trips, in nanoseconds.
    pub(crate) map_round_trip_ns: AtomicU64,
}

impl Counted {
    /// Puts these counts in `metrics`.
    pub(crate) fn fill(&self, metrics: &mut libretrv_admin::results::Metrics) {
        let read = |count: &AtomicU64| count.load(Ordering::Relaxed);
        metrics.store.ticks_dropped = read(&self.ticks_dropped);
        metrics.store.relays_dropped = read(&self.relays_dropped);
        metrics.map_echoes = read(&self.map_echoes);
        metrics.map_round_trip_ns = read(&self.map_round_trip_ns);
    }
}

impl Shared {
    /// The sign-up rules in force (`crate::web`): trvd.yaml's `auth.signup` and `auth.approval`,
    /// or what an admin switched them to (`auth.signup`, kept in the store).
    pub(crate) fn sign_up_rules(&self) -> crate::identity::SignUpRules {
        *lock(&self.sign_up)
    }

    /// Changes the sign-up rules in force with `change`; returns them.
    pub(crate) fn switch_sign_up(
        &self,
        change: impl FnOnce(&mut crate::identity::SignUpRules),
    ) -> crate::identity::SignUpRules {
        let mut rules = lock(&self.sign_up);
        change(&mut rules);
        *rules
    }

    /// Where a job about `account`'s player goes: its world's thread while it is in one, else the
    /// store thread's host, which holds no served world (`crate::world_threads`).
    pub(crate) fn host_of(&self, account: AccountId) -> crate::store_actor::WorldHandle {
        self.worlds.of_account(account).map_or_else(
            || self.store.clone().into(),
            |(_, instance)| instance.host.clone(),
        )
    }

    /// The abilities the engine runs, of [`Shared::world_content`], made at the first call.
    pub(crate) fn engine_abilities(&self) -> Arc<crate::world::actions::EngineAbilities> {
        let content = self.world_content.get();
        let made = self.engine_abilities.get_or_init(|| {
            Arc::new(
                crate::world::actions::EngineAbilities::of(
                    &content.abilities,
                    &content.prefabs,
                    &content.items,
                )
                .with_forms(&content.forms, &content.abilities),
            )
        });
        Arc::clone(made)
    }

    pub(crate) fn next_conn_id(&self) -> u64 {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    /// A fresh entity id, unique across instances, never 0 (P1 ignores entity 0) and above every
    /// id the hub entry gives entities of its own ([`HubEntry::highest_entity_id`]). It is the
    /// next of libretrv-world's one counter, which the world host's registry draws from too.
    pub(crate) fn next_entity_id(&self) -> u64 {
        self.entity_ids.next().0
    }

    /// Whether trvd serves the tutorial world (`world.tutorial`, with the new-account start it
    /// rides on: [`crate::world::content::HubEntry::new_start`]).
    pub(crate) fn serves_tutorial(&self) -> bool {
        (self.hub_entry.new_start()).is_some_and(|start| start.tutorial)
    }

    /// Sends `account`'s next logins to `world`, or back to the hub with `None` (`world.assign`,
    /// for tests before the world change).
    pub(crate) fn assign(&self, account: AccountId, world: Option<WorldId>) {
        let mut assignments = lock(&self.assignments);
        match world {
            Some(world) => assignments.insert(account, world),
            None => assignments.remove(&account),
        };
    }

    /// Notes that `session`'s player left `world` at `at`, its connection ended: its next login
    /// within [`RETURN_WINDOW`] goes back there, unless its client logged out first or since
    /// ([`Shared::logged_out`]) or the world is not one a login goes back to.
    pub(crate) fn left_world(
        &self,
        session: &crate::sessions::Session,
        world: &libretrv_store::World,
        at: Option<[f32; 3]>,
    ) {
        let account = session.account.id;
        let mut left = lock(&self.left_worlds);
        if session.logged_out() || !returns_to(world.kind) {
            left.remove(&account);
            return;
        }
        let world = world.id;
        let entry = LeftWorld {
            world,
            at,
            left: Instant::now(),
        };
        left.insert(account, entry);
    }

    /// Notes that `session`'s client logged out, a clean end: its next login goes where any login
    /// goes.
    pub(crate) fn logged_out(&self, session: &crate::sessions::Session) {
        let mut left = lock(&self.left_worlds);
        session.set_logged_out();
        left.remove(&session.account.id);
    }

    /// The world `account`'s player was in at an unclean end within [`RETURN_WINDOW`], if a login
    /// goes back there. A session whose connection went silent may still stand in its world when
    /// the login that replaces it comes: that world.
    async fn last_world(&self, account: AccountId) -> Option<LeftWorld> {
        let left = lock(&self.left_worlds).remove(&account);
        let live = self.registry.in_world(account);
        let live = live.filter(|session| !session.logged_out());
        let Some((session, instance)) = live.and_then(|_| self.worlds.of_account(account)) else {
            return left.filter(|left| left.left.elapsed() <= RETURN_WINDOW);
        };
        if !returns_to(instance.world.kind) {
            return None;
        }
        let at = (instance.host).call_world(move |_, host| host.position_of(session));
        Some(LeftWorld {
            world: instance.world.id,
            at: at.await.ok().flatten(),
            left: Instant::now(),
        })
    }

    /// Where `account`'s login goes, in order.
    pub(crate) async fn assigned(self: &Arc<Self>, account: AccountId) -> Option<LoginWorld> {
        let placed = |instance| LoginWorld {
            instance,
            arrival: None,
        };
        let world = lock(&self.assignments).get(&account).copied();
        if let Some(world) = world
            && let Ok(Some(instance)) = crate::travel::serve_named(self, world).await
        {
            return Some(placed(instance));
        }
        if let Some(left) = self.last_world(account).await {
            let live = |instance: &Arc<crate::world::Instance>| {
                let now = crate::travel::unix_now();
                !libretrv_world::world_expired(&instance.world, self.world_lifetime, now)
            };
            let back = crate::travel::serve_named(self, left.world).await;
            if let Some(instance) = back.ok().flatten().filter(live) {
                let seat = move |_: &mut Store, host: &mut crate::world::host::WorldHost| {
                    host.login_back(left.world, account, left.at)
                };
                // A delve that closed or filled up takes nobody back.
                if let Ok(Ok(arrival)) = instance.host.call_world(seat).await {
                    info!(%account, world = %left.world, "a login goes back to the world its player left at an unclean end");
                    return Some(LoginWorld { instance, arrival });
                }
            }
        }
        if self.serves_tutorial() {
            let begins =
                move |store: &mut Store| crate::world::host::begins_in_tutorial(store, account);
            if self.store.call(begins).await.unwrap_or(false) {
                match crate::travel::serve_tutorial(self).await {
                    Ok(instance) => return Some(placed(instance)),
                    Err(code) => {
                        warn!(%account, code, "no tutorial world could be served; the login goes to the hub");
                    }
                }
            }
        }
        crate::travel::live_hub(self).await.map(placed)
    }
}

const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// Accepts connections on `listener` until `stop` is cancelled (at shutdown, or a run's world's
/// end), then closes it. Every connection is checked against the ACL and the per-address limit
/// before any byte is read; refused ones are dropped at once.
pub(crate) fn spawn_accept<F, Fut>(
    shared: &Arc<Shared>,
    listener: TcpListener,
    role: &'static str,
    stop: CancellationToken,
    handler: F,
) -> JoinHandle<()>
where
    F: Fn(Arc<Shared>, TcpStream, SocketAddr, ConnPermit) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let task_shared = Arc::clone(shared);
    shared.tracker.spawn(async move {
        let shared = task_shared;
        loop {
            let accepted = tokio::select! {
                () = stop.cancelled() => break,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((stream, peer)) => {
                    let ip = peer_ip(&peer);
                    if !shared.acl.allows(ip) {
                        info!(role, peer = %ip, "connection refused: source not in access.allowed_cidrs");
                        // Counted without the address.
                        shared.telemetry.issue("misuse", "access_refused");
                        drop(stream);
                        continue;
                    }
                    if shared.moderation.denies(ip) {
                        // An admin denied the address (`access.deny`); neither logged nor
                        // counted with it.
                        debug!(role, "connection refused: the address is denied");
                        shared.telemetry.issue("admission", "address_denied");
                        drop(stream);
                        continue;
                    }
                    let Some(permit) = shared.limiter.try_acquire(ip) else {
                        warn!(
                            role,
                            peer = %ip,
                            "connection refused: too many connections from this address (limits.connections_per_ip)"
                        );
                        shared.telemetry.issue("misuse", "per_ip_refused");
                        drop(stream);
                        continue;
                    };
                    if let Err(error) = tune_socket(&stream, shared.timeouts.dead_peer) {
                        // Without them a vanished client is only found by the send timeout,
                        // and only while trvd has data for it.
                        warn!(
                            role,
                            %error,
                            "a socket option for dead-peer detection was refused (timeouts.dead_peer)"
                        );
                    }
                    shared
                        .tracker
                        .spawn(handler(Arc::clone(&shared), stream, peer, permit));
                }
                Err(error) => {
                    warn!(role, %error, "accept failed; retrying");
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                }
            }
        }
        debug!(role, "listener closed");
    })
}

/// One world instance as [`RunningServer::worlds`] reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldEndpoint {
    /// Local world id.
    pub id: i64,
    /// World name.
    pub name: String,
    /// What the world is for.
    pub kind: WorldKind,
    /// The instance's port (the same on every world address).
    pub port: u16,
    /// Bound addresses.
    pub addrs: Vec<SocketAddr>,
    /// The block players appear on (libretrv-world's spawn of the world).
    pub spawn: [i32; 3],
}

/// Why a server stopped on its own, as [`RunningServer::run_until`] reports it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    /// Part of trvd stopped while it ran (the admin endpoint); it was shut down.
    #[error("{0}")]
    Failed(String),
}

/// A started server.
pub struct RunningServer {
    pub(crate) shared: Arc<Shared>,
    as_addrs: Vec<SocketAddr>,
    auth_addrs: Vec<SocketAddr>,
    metrics_addrs: Vec<SocketAddr>,
    admin_path: Option<PathBuf>,
    admin_task: Option<JoinHandle<io::Result<()>>>,
    mod_path: Option<PathBuf>,
    mod_task: Option<JoinHandle<io::Result<()>>>,
    store_actor: Option<StoreActor>,
}

impl std::fmt::Debug for RunningServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunningServer")
            .field("as_addrs", &self.as_addrs)
            .field("admin_path", &self.admin_path)
            .finish_non_exhaustive()
    }
}

impl RunningServer {
    /// Set once trvd stopped at the end of an admin's countdown that asked for a restart
    /// (`server.shutdown` with `restart`): `main` then exits with
    /// [`EXIT_RESTART`](crate::moderation::EXIT_RESTART).
    #[must_use]
    pub fn restart_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.shared.moderation.restart_flag()
    }

    /// The bound AS addresses (with the ports the OS picked).
    #[must_use]
    pub fn as_addrs(&self) -> &[SocketAddr] {
        &self.as_addrs
    }

    /// The bound login endpoint addresses (`listen.auth`).
    #[must_use]
    pub fn auth_addrs(&self) -> &[SocketAddr] {
        &self.auth_addrs
    }

    /// The bound metrics scrape endpoint addresses (`listen.metrics`).
    #[must_use]
    pub fn metrics_addrs(&self) -> &[SocketAddr] {
        &self.metrics_addrs
    }

    /// Every running world instance, in slot order.
    #[must_use]
    pub fn worlds(&self) -> Vec<WorldEndpoint> {
        self.shared
            .worlds
            .all()
            .iter()
            .map(|instance| WorldEndpoint {
                id: instance.world.id.0,
                name: instance.world.name.clone(),
                kind: instance.world.kind,
                port: instance.port,
                addrs: instance.addrs.clone(),
                spawn: instance.spawn(),
            })
            .collect()
    }

    /// The hub's port, the one world assignments name.
    #[must_use]
    pub fn hub_port(&self) -> Option<u16> {
        self.shared.worlds.hub().map(|hub| hub.port)
    }

    /// The admin socket, when one is served.
    #[must_use]
    pub fn admin_socket(&self) -> Option<&Path> {
        self.admin_path.as_deref()
    }

    /// The moderator socket, when one is served.
    #[must_use]
    pub fn moderator_socket(&self) -> Option<&Path> {
        self.mod_path.as_deref()
    }

    /// Operations on the live worlds that have no wire message yet (block edits, cornerstones,
    /// world changes) and reads of the world state, for tests and tools (crate::world::ops).
    #[must_use]
    pub fn world_ops(&self) -> WorldOps {
        WorldOps::new(Arc::clone(&self.shared))
    }

    /// Runs until `signal` completes, or until part of trvd stops on its own, then shuts down
    /// gracefully.
    pub async fn run_until(self, signal: impl Future<Output = ()>) -> Result<(), RunError> {
        let fatal = self.shared.fatal.clone();
        let stop = self.shared.moderation.stop.clone();
        let failed = tokio::select! {
            () = signal => false,
            () = stop.cancelled() => false,
            () = fatal.cancelled() => true,
        };
        let failure = failed.then(|| {
            lock(&self.shared.failure)
                .clone()
                .unwrap_or_else(|| "a part of trvd stopped".to_owned())
        });
        self.shutdown().await;
        match failure {
            None => Ok(()),
            Some(reason) => Err(RunError::Failed(reason)),
        }
    }

    /// Graceful shutdown: report `STOPPING=1`, stop accepting, end every session (closing
    /// its connections), wait for the connection tasks and the admin endpoint (up to the
    /// shutdown grace period), then finish every queued store write and close the database.
    pub async fn shutdown(mut self) {
        let shared = Arc::clone(&self.shared);
        info!("shutting down");
        shared.notifier.stopping();
        shared.tracker.close();
        shared.shutdown.cancel();
        shared.registry.end_all("trvd is shutting down");
        shared
            .notifier
            .status("stopping: closing connections and the store");
        let grace = shared.timeouts.shutdown_grace;
        for task in [self.admin_task.take(), self.mod_task.take()]
            .into_iter()
            .flatten()
        {
            match tokio::time::timeout(grace, task).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(error))) => warn!(%error, "the admin endpoint failed"),
                Ok(Err(error)) => warn!(%error, "the admin endpoint task failed"),
                Err(_) => warn!("the admin endpoint did not stop within the grace period"),
            }
        }
        for path in [self.admin_path.as_deref(), self.mod_path.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Err(error) = std::fs::remove_file(path)
                && error.kind() != io::ErrorKind::NotFound
            {
                debug!(%error, path = %path.display(), "admin socket not removed");
            }
        }
        if tokio::time::timeout(grace, shared.tracker.wait())
            .await
            .is_err()
        {
            warn!(
                tasks = shared.tracker.len(),
                "connections still open after the grace period; dropping them"
            );
        }
        shared.worlds.stop_threads().await;
        if let Some(actor) = self.store_actor.take() {
            actor.shutdown().await;
        }
        // Last, once the connections' tallies ended with them and each world thread gave its
        // last second, the leaves queued at the stop among it.
        crate::telemetry::finish(&shared).await;
        crate::traffic::finish(&shared).await;
        info!("trvd stopped");
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        // Dropped without shutdown(): at least stop every task; the store actor closes the
        // database once its queue is done.
        self.shared.shutdown.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn running() -> RunningServer {
        let entry = HubEntry::synthetic(None).unwrap();
        ServerBuilder::new(FramingKeys::new([1; 16], [2; 16]), "TEST-1")
            .store(Store::open_in_memory().unwrap())
            .hub_entry(Arc::new(entry))
            .start()
            .await
            .unwrap()
    }

    /// The potato's `dead_peer: 180` with `idle` off: a send waits 3 minutes, as long as the
    /// kernel keeps the socket, so a link drop that short keeps the player.
    #[test]
    fn send_waits_on_silent_peer() {
        let potato = Timeouts {
            dead_peer: Duration::from_secs(180),
            ..Timeouts::default()
        };
        assert_eq!(send_timeout(&potato), Duration::from_secs(180));
        assert_eq!(send_timeout(&Timeouts::default()), Duration::from_secs(60));
        let idle = Timeouts {
            idle: Some(Duration::from_secs(30)),
            ..potato
        };
        assert_eq!(send_timeout(&idle), Duration::from_secs(30));
    }

    #[tokio::test]
    async fn admin_endpoint_exit_stops_trvd() {
        let server = running().await;
        let shared = Arc::clone(&server.shared);
        // The endpoint's listener fails while trvd runs.
        let ended = watch_admin(
            async { Err(io::Error::other("the listener failed")) },
            Arc::clone(&shared),
        )
        .await;
        assert!(ended.is_err());
        assert!(shared.fatal.is_cancelled());
        // run_until returns without its signal, with the reason, after a graceful shutdown.
        let stopped = tokio::time::timeout(
            Duration::from_secs(10),
            server.run_until(std::future::pending()),
        )
        .await
        .expect("run_until returns on its own");
        match stopped {
            Err(RunError::Failed(reason)) => {
                assert!(reason.contains("the listener failed"), "{reason}");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
        assert!(shared.shutdown.is_cancelled(), "trvd shut down");
    }

    #[tokio::test]
    async fn admin_endpoint_shutdown_is_clean() {
        let server = running().await;
        let shared = Arc::clone(&server.shared);
        shared.shutdown.cancel();
        let ended = watch_admin(async { Ok(()) }, Arc::clone(&shared)).await;
        assert!(ended.is_ok());
        assert!(!shared.fatal.is_cancelled());
        assert_eq!(server.run_until(std::future::ready(())).await, Ok(()));
    }
}
