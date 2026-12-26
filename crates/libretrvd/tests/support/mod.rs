//! Shared test support: trvd in-process on loopback with OS-assigned ports and arbitrary test
//! keys. It serves a synthetic hub entry whose players it builds from made-up class bodies,
//! unless a test brings its own entry ([`synthetic_entry`]). Also a small protocol client built
//! from libretrv-frame and libretrv-codec (not libretrv-client).

#![allow(dead_code)] // every test binary uses a different part

pub mod columns;
pub mod e2e;
pub mod entry;
pub mod store;
pub mod web;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use ipnet::IpNet;
use libretrv_admin::results::{AccountSummary, ImportStatus};
use libretrv_admin::{
    AccountAllowParams, AccountRef, AdminClient, DisplayName, GlyphAccountId, ImportSkipParams,
    Request,
};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{
    LocalTicket, Message, RawMessage, Secret, mint_local_ticket, split_messages_hinted,
};
use libretrv_frame::{Flag, FrameCodec, FramingKeys, OutFrame, Role};
use libretrv_store::Store;
use libretrvd::protocol;
use libretrvd::reading::{self, WorldAssignment};
use libretrvd::world::content::PlayerBuilder;
use libretrvd::{Limits, RecordingNotifier, RunningServer, ServerBuilder, Timeouts};
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

/// Upper bound for any single wait in a test.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The version-check string the test server expects.
pub const VERSION: &str = "STABLE-103-455";

/// A log writer that keeps everything written to it, for tests that read trvd's log lines.
#[derive(Clone, Default)]
pub struct Captured(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    /// Everything written so far, as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Made-up framing key and IV: the frame layer works with any 16-byte pair.
pub fn keys() -> FramingKeys {
    FramingKeys::new(
        core::array::from_fn(|i| 0x30 + i as u8),
        core::array::from_fn(|i| 0x90 ^ (i as u8)),
    )
}

/// Unix socket paths are limited to 108 bytes, so keep socket directories short.
pub fn short_tempdir() -> TempDir {
    let base = std::env::temp_dir();
    let base = if base.as_os_str().len() <= 60 {
        base
    } else {
        PathBuf::from("/tmp")
    };
    tempfile::Builder::new()
        .prefix("trvd")
        .tempdir_in(base)
        .unwrap()
}

/// Test settings: short timeouts so failures show quickly.
pub fn timeouts() -> Timeouts {
    Timeouts {
        login: Duration::from_secs(5),
        idle: None,
        dead_peer: Duration::from_secs(60),
        keepalive: Duration::from_secs(20),
        mapdata_first_ping: Duration::from_secs(60),
        mapdata_ping: Duration::from_secs(60),
        world_time_sync: Duration::from_secs(600),
        world_login: Duration::from_secs(10),
        world_change: libretrvd::Timeouts::default().world_change,
        shutdown_grace: Duration::from_secs(5),
        hold_answer: None,
    }
}

/// Work done on the store before the server starts.
pub type Prepare = Box<dyn FnOnce(&mut Store) + Send>;

/// How a test server is set up.
pub struct Options {
    pub timeouts: Timeouts,
    pub limits: Limits,
    pub allowed_cidrs: Option<Vec<IpNet>>,
    pub prepare: Option<Prepare>,
    /// The hub entry and the players trvd builds into it; the synthetic one
    /// ([`synthetic_entry`]) when `None`, its players reading `world_content`'s items as
    /// startup's do.
    pub content: Option<Arc<libretrvd::HubEntry>>,
    /// The class numbering; trvd's default (the exe's class enum) when `None`.
    pub class_numbering: Option<libretrvd::ClassNumbering>,
    /// Local account ids whose `!` chat lines are commands (`admin.chat_accounts`); none by
    /// default. A fresh store gives the first account it allows id 1.
    pub chat_accounts: Vec<i64>,
    /// Local account ids whose `!` chat lines are moderation commands (`admin.moderators`);
    /// none by default.
    pub moderators: Vec<i64>,
    /// The mobs `!spawn` brings into being (`libretrvd::world::content::MobCatalog::synthetic` for
    /// the observed births without an install); none by default, as on the placeholder content.
    pub mobs: Option<Arc<libretrvd::world::content::MobCatalog>>,
    /// Map streaming (`world.map_stream`); off by default. Needs `content` with map columns.
    pub map_stream: Option<libretrvd::MapStreamSettings>,
    /// How far an adventure world's columns stream; trvd's default radius when `None`.
    pub adventure_stream: Option<libretrvd::MapStreamSettings>,
    /// How streaming paces its columns: at once with every movement tick by default
    /// (`StreamPacing::IMMEDIATE`), so that a walk is sent its columns as it goes.
    pub stream_pacing: libretrvd::StreamPacing,
    /// The captured map columns past the entry's (`world.map_columns`); none by default. Needs
    /// `map_stream`.
    pub map_columns: Option<Arc<libretrvd::CapturedColumns>>,
    /// What lies past the hub's plaza (`world.map_beyond`, `world.map_seed`); trvd's default,
    /// ground generated with seed 0, when `None`.
    pub map_beyond: Option<libretrvd::MapBeyond>,
    /// The store's rows in place of data/store.yaml's; none by default.
    pub store_data: Option<Arc<libretrvd::world::content::StoreData>>,
    /// The blueprints `!stamp` places; none by default.
    pub blueprints: Option<Arc<libretrvd::Blueprints>>,
    /// The world content (`world.content`): the placeholder tables, without an item catalog,
    /// when `None`.
    pub world_content: Option<Arc<libretrv_world::WorldContent>>,
    /// The Shadow Tower; none by default.
    pub tower: Option<Arc<libretrv_world::tower::Tower>>,
    /// The telemetry's settings, its thresholds among them; trvd's default, on with its
    /// records in memory, when `None`.
    pub telemetry: Option<libretrvd::telemetry::TelemetrySettings>,
    /// The telemetry writes its files into [`Harness::telemetry_dir`] rather than keeping its
    /// records in memory.
    pub telemetry_files: bool,
    /// The geode hub (`world.geode_hub`); none by default, and its joins are refused.
    pub geode_hub: Option<libretrvd::GeodeHub>,
    /// The Geode caves' switch (`world.geode_caves`); off by default.
    pub geode_caves: bool,
    /// The Everdark's switch (`world.everdark`); off by default.
    pub everdark: bool,
    /// The Drowned World's switch (`world.drowned`); off by default.
    pub drowned: bool,
    /// The Cursed Skylands' switch (`world.skylands`); off by default.
    pub skylands: bool,
    /// The caves' kits, as the dungeon archive gives them; none by default.
    pub cave_kits: Option<Arc<libretrv_world::geode::ground::CaveKits>>,
    /// Who may log in and how; Glyph tickets when `None`.
    pub auth: Option<libretrvd::AuthSettings>,
    /// The dungeon archive's `poi` folder the coin games and PvP matches read their maps from
    /// (`world.dungeon_archive`); none by default.
    pub minigame_archive: Option<PathBuf>,
    /// A folder of world data files read over the built-in ones (`world.data_dir`); none by
    /// default.
    pub data_dir: Option<PathBuf>,
    /// The hub's plaza blueprint or, for the archive hub, its whole kit; none by default.
    pub hub_plaza: Option<libretrvd::world::columns::HubPlaza>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeouts: timeouts(),
            limits: Limits::default(),
            allowed_cidrs: None,
            prepare: None,
            content: None,
            class_numbering: None,
            chat_accounts: Vec::new(),
            moderators: Vec::new(),
            mobs: None,
            map_stream: None,
            adventure_stream: None,
            stream_pacing: libretrvd::StreamPacing::IMMEDIATE,
            map_columns: None,
            map_beyond: None,
            store_data: None,
            blueprints: None,
            world_content: None,
            tower: None,
            telemetry: None,
            telemetry_files: false,
            geode_hub: None,
            geode_caves: false,
            everdark: false,
            drowned: false,
            skylands: false,
            cave_kits: None,
            auth: None,
            minigame_archive: None,
            data_dir: None,
            hub_plaza: None,
        }
    }
}

/// What a restart keeps of the [`Options`].
struct Settings {
    timeouts: Timeouts,
    limits: Limits,
    allowed_cidrs: Option<Vec<IpNet>>,
    content: Arc<libretrvd::HubEntry>,
    class_numbering: Option<libretrvd::ClassNumbering>,
    chat_accounts: Vec<i64>,
    moderators: Vec<i64>,
    mobs: Option<Arc<libretrvd::world::content::MobCatalog>>,
    map_stream: Option<libretrvd::MapStreamSettings>,
    adventure_stream: Option<libretrvd::MapStreamSettings>,
    stream_pacing: libretrvd::StreamPacing,
    map_columns: Option<Arc<libretrvd::CapturedColumns>>,
    map_beyond: Option<libretrvd::MapBeyond>,
    store_data: Option<Arc<libretrvd::world::content::StoreData>>,
    blueprints: Option<Arc<libretrvd::Blueprints>>,
    world_content: Option<Arc<libretrv_world::WorldContent>>,
    tower: Option<Arc<libretrv_world::tower::Tower>>,
    telemetry: Option<libretrvd::telemetry::TelemetrySettings>,
    geode_hub: Option<libretrvd::GeodeHub>,
    geode_caves: bool,
    everdark: bool,
    drowned: bool,
    skylands: bool,
    cave_kits: Option<Arc<libretrv_world::geode::ground::CaveKits>>,
    auth: Option<libretrvd::AuthSettings>,
    minigame_archive: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    hub_plaza: Option<libretrvd::world::columns::HubPlaza>,
}

/// The hub entry trvd's tests serve unless they bring their own: the synthetic one, whose
/// players trvd builds from made-up class bodies without an install, every class available
/// (`HubEntry::synthetic`).
pub fn synthetic_entry() -> Arc<libretrvd::HubEntry> {
    Arc::new(libretrvd::HubEntry::synthetic(None).unwrap())
}

/// The telemetry's folder in a harness's temporary directory ([`Options::telemetry_files`]).
const TELEMETRY_DIR: &str = "telemetry";

/// A running trvd with a file database and an admin socket in temporary directories.
pub struct Harness {
    /// Whether the players [`enter`] brings in pass over the badges their world pays on its own
    /// clock, and the thread steps it completes so ([`Client::badges_aside`]); off by default.
    pub badges_aside: bool,
    pub dir: TempDir,
    pub sock_dir: TempDir,
    pub db_path: PathBuf,
    pub notifier: Arc<RecordingNotifier>,
    server: Option<RunningServer>,
    settings: Settings,
}

impl Harness {
    pub async fn start() -> Self {
        Self::start_with(Options::default()).await
    }

    pub async fn start_with(options: Options) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("trvd.db");
        let mut store = Store::open(&db_path).unwrap();
        let telemetry = match (options.telemetry, options.telemetry_files) {
            (settings, true) => Some(libretrvd::telemetry::TelemetrySettings {
                dir: Some(dir.path().join(TELEMETRY_DIR)),
                ..settings.unwrap_or_default()
            }),
            (settings, false) => settings,
        };
        if let Some(prepare) = options.prepare {
            prepare(&mut store);
        }
        let content = match (options.content, &options.world_content) {
            (Some(content), _) => content,
            (None, Some(world)) => {
                let players = PlayerBuilder::synthetic().with_items(Arc::clone(&world.items));
                Arc::new(libretrvd::HubEntry::synthetic_with(players, None).unwrap())
            }
            (None, None) => synthetic_entry(),
        };
        let mut harness = Self {
            badges_aside: false,
            dir,
            sock_dir: short_tempdir(),
            db_path,
            notifier: Arc::new(RecordingNotifier::default()),
            server: None,
            settings: Settings {
                timeouts: options.timeouts,
                limits: options.limits,
                allowed_cidrs: options.allowed_cidrs,
                content,
                class_numbering: options.class_numbering,
                chat_accounts: options.chat_accounts,
                moderators: options.moderators,
                mobs: options.mobs,
                map_stream: options.map_stream,
                adventure_stream: options.adventure_stream,
                stream_pacing: options.stream_pacing,
                map_columns: options.map_columns,
                map_beyond: options.map_beyond,
                store_data: options.store_data,
                blueprints: options.blueprints,
                world_content: options.world_content,
                tower: options.tower,
                telemetry,
                geode_hub: options.geode_hub,
                geode_caves: options.geode_caves,
                everdark: options.everdark,
                drowned: options.drowned,
                skylands: options.skylands,
                cave_kits: options.cave_kits,
                auth: options.auth,
                minigame_archive: options.minigame_archive,
                data_dir: options.data_dir,
                hub_plaza: options.hub_plaza,
            },
        };
        let server = harness.builder().store(store).start().await.unwrap();
        harness.server = Some(server);
        harness
    }

    /// A builder with this harness's settings, admin socket and notifier; no store yet.
    fn builder(&self) -> ServerBuilder {
        let settings = &self.settings;
        let mut builder = ServerBuilder::new(keys(), VERSION)
            .build_profile("TEST-BUILD")
            .admin_socket(self.sock_dir.path().join("admin.sock"), None)
            .moderator_socket(self.sock_dir.path().join("mod.sock"), None)
            .chat_moderators(
                (settings.moderators.iter())
                    .map(|&id| libretrv_store::AccountId(id))
                    .collect(),
            )
            .timeouts(settings.timeouts)
            .limits(settings.limits)
            .chat_accounts(
                settings
                    .chat_accounts
                    .iter()
                    .map(|&id| libretrv_store::AccountId(id))
                    .collect(),
            )
            .hub_entry(Arc::clone(&settings.content))
            .stream_pacing(settings.stream_pacing)
            .notifier(self.notifier.clone());
        if let Some(cidrs) = &settings.allowed_cidrs {
            builder = builder.allowed_cidrs(cidrs.clone());
        }
        if let Some(numbering) = &settings.class_numbering {
            builder = builder.class_numbering(numbering.clone());
        }
        if let Some(mobs) = &settings.mobs {
            builder = builder.mobs(Arc::clone(mobs));
        }
        if let Some(stream) = settings.map_stream {
            builder = builder.map_stream(stream);
        }
        if let Some(stream) = settings.adventure_stream {
            builder = builder.adventure_stream(stream);
        }
        if let Some(columns) = &settings.map_columns {
            builder = builder.map_columns(Arc::clone(columns));
        }
        if let Some(beyond) = settings.map_beyond {
            builder = builder.map_beyond(beyond);
        }
        if let Some(data) = &settings.store_data {
            builder = builder.store_data(Arc::clone(data));
        }
        if let Some(blueprints) = &settings.blueprints {
            builder = builder.blueprints(Arc::clone(blueprints));
        }
        if let Some(content) = &settings.world_content {
            builder = builder.world_content(Arc::clone(content));
        }
        if let Some(tower) = &settings.tower {
            builder = builder.tower(Arc::clone(tower));
        }
        if let Some(telemetry) = &settings.telemetry {
            builder = builder.telemetry(telemetry.clone());
        }
        if let Some(geode) = &settings.geode_hub {
            builder = builder.geode_hub(geode.clone());
        }
        builder = builder.geode_caves(settings.geode_caves);
        builder = builder
            .everdark(settings.everdark)
            .drowned(settings.drowned)
            .skylands(settings.skylands);
        if let Some(kits) = &settings.cave_kits {
            builder = builder.cave_kits(Arc::clone(kits));
        }
        if let Some(archive) = &settings.minigame_archive {
            builder = builder.minigame_archive(archive.clone());
        }
        if let Some(dir) = &settings.data_dir {
            builder = builder.data_dir(dir.clone());
        }
        if let Some(plaza) = &settings.hub_plaza {
            builder = builder.hub_plaza(plaza.clone());
        }
        if let Some(auth) = &settings.auth {
            let endpoint = SocketAddr::from(([127, 0, 0, 1], 0));
            builder = builder.auth(auth.clone()).auth_listen(vec![endpoint]);
        }
        builder
    }

    /// Starts trvd again on the same database file and admin socket, after [`Harness::stop`]
    /// (or stops it first).
    pub async fn restart(&mut self) {
        self.stop().await;
        let server = self
            .builder()
            .store_path(&self.db_path)
            .start()
            .await
            .unwrap();
        self.server = Some(server);
    }

    /// Where the telemetry writes with [`Options::telemetry_files`].
    pub fn telemetry_dir(&self) -> PathBuf {
        self.dir.path().join(TELEMETRY_DIR)
    }

    pub fn server(&self) -> &RunningServer {
        self.server.as_ref().unwrap()
    }

    pub fn as_addr(&self) -> SocketAddr {
        self.server().as_addrs()[0]
    }

    /// The login endpoint's address ([`Options::auth`]).
    pub fn auth_addr(&self) -> SocketAddr {
        self.server().auth_addrs()[0]
    }

    pub fn hub_port(&self) -> u16 {
        self.server().hub_port().unwrap()
    }

    pub fn hub_addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.hub_port()))
    }

    pub fn admin_path(&self) -> &Path {
        self.server().admin_socket().unwrap()
    }

    pub async fn admin(&self) -> AdminClient {
        AdminClient::connect(self.admin_path()).await.unwrap()
    }

    /// A client of the moderator socket (`admin.mod_socket`).
    pub async fn moderator(&self) -> AdminClient {
        let path = self.server().moderator_socket().unwrap();
        AdminClient::connect(path).await.unwrap()
    }

    /// Allows `glyph` with a display name and skips its first-entrance import, so it can log
    /// in; returns its local account id.
    pub async fn allow_and_skip(&self, glyph: u64, name: &str) -> u64 {
        self.allow(glyph, Some(name)).await
    }

    /// Allows `glyph` without a display name, as a sign-up makes an account, and skips its
    /// import; returns its local id.
    pub async fn allow_unnamed(&self, glyph: u64) -> u64 {
        self.allow(glyph, None).await
    }

    async fn allow(&self, glyph: u64, name: Option<&str>) -> u64 {
        let mut admin = self.admin().await;
        let account: AccountSummary = admin
            .call_as(&Request::AccountAllow(AccountAllowParams {
                glyph_account_id: GlyphAccountId::new(glyph.to_string()).unwrap(),
                display_name: name.map(|name| DisplayName::new(name).unwrap()),
            }))
            .await
            .unwrap();
        let status: ImportStatus = admin
            .call_as(&Request::ImportSkip(ImportSkipParams {
                account: AccountRef::Id(account.id),
                confirm: true,
            }))
            .await
            .unwrap();
        assert_eq!(status.state, libretrv_admin::ImportState::Imported);
        account.id.0
    }

    /// Gives the local account `account` `credits` credits, as an admin's `wallet.grant` does.
    pub async fn give_credits(&self, account: u64, credits: i64) {
        let grant = Request::WalletGrant(libretrv_admin::WalletGrantParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            currency: libretrv_admin::CurrencyName::Credits,
            amount: credits,
        });
        let _: libretrv_admin::results::WalletReport =
            self.admin().await.call_as(&grant).await.unwrap();
    }

    /// `account` earns the collectable `key`, as an admin's `collection.grant` gives it (trvd's
    /// world host's collections).
    pub async fn collect(&self, account: u64, key: &str) {
        let mut admin = self.admin().await;
        let grant = Request::CollectionGrant(libretrv_admin::CollectionParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            prefab: Some(libretrv_admin::CollectableKey::new(key).unwrap()),
            kind: None,
        });
        admin.call(&grant).await.unwrap();
    }

    /// `account`'s all-collections test switch on, as an admin's `account.collections all` turns
    /// it: every collectable owned, with its bonuses.
    pub async fn collect_all(&self, account: u64) {
        let mut admin = self.admin().await;
        let switch = Request::AccountCollections(libretrv_admin::AccountCollectionsParams {
            account: AccountRef::Id(libretrv_admin::AccountId(account)),
            mode: libretrv_admin::CollectionsMode::All,
        });
        admin.call(&switch).await.unwrap();
    }

    /// Waits until `trvctl status` reports `count` sessions.
    pub async fn wait_for_sessions(&self, count: usize) {
        let mut admin = self.admin().await;
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let status: libretrv_admin::results::ServerStatus =
                admin.call_as(&Request::Status).await.unwrap();
            if status.sessions.len() == count {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "still {} sessions, expected {count}",
                status.sessions.len()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until `world.list` reports `count` players across all worlds.
    pub async fn wait_for_players(&self, count: u32) {
        self.wait_for_players_within(count, TIMEOUT).await;
    }

    /// [`Harness::wait_for_players`], at most `limit`.
    pub async fn wait_for_players_within(&self, count: u32, limit: Duration) {
        let mut admin = self.admin().await;
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let worlds: Vec<libretrv_admin::results::WorldSummary> =
                admin.call_as(&Request::WorldList).await.unwrap();
            let players: u32 = worlds.iter().map(|world| world.players).sum();
            if players == count {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "still {players} players, expected {count}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The running server, taken from the harness (for a test that runs it to its end itself).
    pub fn take_server(&mut self) -> RunningServer {
        self.server.take().expect("a running server")
    }

    /// Graceful shutdown, bounded by [`TIMEOUT`].
    pub async fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            tokio::time::timeout(TIMEOUT, server.shutdown())
                .await
                .expect("shutdown did not finish in time");
        }
    }
}

/// The made-up launcher (0x222) that [`conveyance`]'s conveyance attaches.
pub const LAUNCHER: &str = "abilities/zq/cannon";

/// The placeholder content with the conveyance at `path`, an item holding 0xA0, in its catalog;
/// its f4 attaches [`LAUNCHER`] in flight (kind 2), which fires the firefly's bullet and the engine
/// runs.
pub fn conveyance(path: &str) -> Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::{AbilityUse, AbilityUses, IDENTITY_COMPONENT, ItemCatalog};
    use libretrv_content::tables::{ItemDef, LAUNCHER_USE, Launcher, MOUNT_DATA_COMPONENT};
    use libretrv_content::tables::{MountAccessory, UseKind, prefab_key};
    let launcher = Launcher {
        bullet: prefab_key(&libretrv_world::mobs::firefly_bullet().path),
        cost: 0.0,
        speed: 12.0,
        gravity: -10.0,
        cooldown: 0.5,
        bone: String::new(),
        lift: -0.25,
        repeat: false,
        life: None,
        mask: Vec::new(),
    };
    let mount = ItemDef {
        components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
        accessories: vec![MountAccessory {
            slot_type: 29,
            attach_point: "AP_head".into(),
            prefab: LAUNCHER.into(),
            stands_for: 17,
            kind: 2,
        }],
        ..ItemDef::new(path)
    };
    let mut content = Arc::unwrap_or_clone(libretrvd::world::tables::placeholder());
    let gun = AbilityUse {
        path: prefab_key(LAUNCHER),
        components: vec![LAUNCHER_USE],
        kind: UseKind::Launcher(launcher),
        ..AbilityUse::default()
    };
    content.abilities = AbilityUses::from_uses([gun]).with_readiness(&content.prefabs);
    Arc::new(content.with_items(ItemCatalog::from_items(vec![mount])))
}

/// A minted placeholder ticket for a fake account.
pub fn ticket(glyph: u64, email: &str) -> LocalTicket {
    mint_local_ticket(
        glyph,
        email,
        time::OffsetDateTime::now_utc() + time::Duration::hours(48),
    )
}

/// A made-up client constant, the value the real client sends in `AUTH_LOGIN` field 3,
/// `SD_LOGIN_FOLLOWUP` field 2 and `WORLD_LOGIN` field 4.
pub const CLIENT_CONSTANT: u64 = 6_120_472_993_517;

/// `AUTH_LOGIN` as the real client builds it (fields 0 to 4).
pub fn auth_login(glyph: u64, ticket: &LocalTicket) -> RawMessage {
    auth_login_with(glyph, ticket.xml().expose(), ticket.signature().expose())
}

pub fn auth_login_with(glyph: u64, xml: &str, signature: &str) -> RawMessage {
    wire::AuthLogin {
        ticket_xml: Secret::new(xml.to_owned()),
        signature: Secret::new(signature.to_owned()),
        account_id: glyph,
        client_constant: Some(CLIENT_CONSTANT),
        unknown_4: 1,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `AUTH_SESSION_DATA` carrying `inner`.
pub fn session_data(inner: impl Into<wire::AuthSessionDataInner>) -> RawMessage {
    wire::AuthSessionData::wrap(inner).to_raw()
}

/// The say channel of the harness's hub, world -80001.
pub const HUB_SAY: &str = "$Channel_Say#-80001";

/// A chat line as the real client sends it on the AS, on the hub's say channel ([`chat_line_on`]).
pub fn chat_line(text: &str) -> RawMessage {
    chat_line_on(text, HUB_SAY)
}

/// A chat line on `channel` as the real client sends it on the AS: `SD_SEND_CHAT` holding
/// `CHAT_MESSAGE {7: text, 9: channel, 10: 1}`.
pub fn chat_line_on(text: &str, channel: &str) -> RawMessage {
    session_data(wire::SdSendChat {
        chat: wire::ChatMessage {
            text: Secret::new(text.to_owned()),
            channel: channel.to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
        unknown_fields: Vec::new(),
    })
}

/// The client's request to join the global chat channel `name` on the AS.
pub fn global_join(name: &str) -> RawMessage {
    session_data(wire::ChannelJoin {
        channel_name: name.to_owned(),
        channel_class: None,
        ..Default::default()
    })
}

/// Standard base64 with padding, as the content files hold it.
pub fn base64(bytes: &[u8]) -> String {
    use base64ct::Encoding;
    base64ct::Base64::encode_string(bytes)
}

/// The login follow-up as the real client sends it: `{0: account, 1: AUTH_RESP2 field 1,
/// 2: the client constant, 4: 1}`.
pub fn login_followup(glyph: u64, followup: u64) -> RawMessage {
    session_data(wire::SdLoginFollowup {
        account_id: Some(glyph),
        followup_token: Some(followup),
        client_constant: Some(CLIENT_CONSTANT),
        unknown_4: Some(1),
        ..Default::default()
    })
}

pub fn auth_handshake(version: &str) -> RawMessage {
    wire::AuthHandshake {
        version: version.to_owned(),
        ..Default::default()
    }
    .to_raw()
}

pub fn world_handshake(glyph: u64, email: &str) -> RawMessage {
    wire::WorldHandshake {
        version: VERSION.to_owned(),
        account_id: glyph,
        email: Secret::new(email.to_owned()),
        ..Default::default()
    }
    .to_raw()
}

pub fn world_login(glyph: u64, token: i64, nonce: i64, ticket: &LocalTicket) -> RawMessage {
    wire::WorldLogin {
        account_id: glyph,
        resp1_token: token,
        unknown_2: 1,
        client_constant: Some(CLIENT_CONSTANT),
        session_nonce: nonce,
        signature: ticket.signature().clone(),
        ticket_xml: ticket.xml().clone(),
        ..Default::default()
    }
    .to_raw()
}

pub fn post_login_ack(glyph: u64, nonce: i64, token: i64) -> RawMessage {
    wire::WorldPostLoginAck {
        account_id: glyph,
        session_nonce: nonce,
        login_finished_token: token,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// How a read ended.
#[derive(Debug)]
pub enum Read {
    Message(RawMessage),
    Closed,
}

/// The client end of one connection.
pub struct Client {
    framed: Box<Framed<TcpStream, FrameCodec>>,
    inbox: VecDeque<RawMessage>,
    /// Mobs this client was shown ([`expect_mobs`]). What they do while alive (their net events
    /// and entity updates, activations aside) is passed over, as their AI runs on its own clock.
    /// So is what their hits do to the players, who always have health: the hit's health events
    /// and the health updates while it comes back.
    pub mobs: std::collections::BTreeSet<u64>,
    /// Whether a badge the world pays on its own clock is passed over: its `OnCompletedBadge`, its
    /// mastery's `GrantExperience` (a `collections/badge/` source), and the store, claims and
    /// mastery updates of its claim ([`badge_payout`]).
    pub badges_aside: bool,
}

impl Client {
    pub async fn connect(addr: SocketAddr) -> Self {
        let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect(addr))
            .await
            .expect("connect timed out")
            .unwrap();
        stream.set_nodelay(true).unwrap();
        Self {
            framed: Box::new(Framed::new(stream, FrameCodec::new(&keys(), Role::Client))),
            inbox: VecDeque::new(),
            mobs: std::collections::BTreeSet::new(),
            badges_aside: false,
        }
    }

    /// The client's end of the connection (its ephemeral port).
    pub fn local_addr(&self) -> SocketAddr {
        self.framed.get_ref().local_addr().unwrap()
    }

    async fn feed(&mut self, frame: OutFrame) -> std::io::Result<()> {
        self.framed
            .send(frame)
            .await
            .map_err(|error| std::io::Error::other(error.to_string()))
    }

    /// One message in a flag-0 frame. Errors (the server closed) are returned, not panicked on.
    pub async fn try_send(&mut self, message: &RawMessage) -> std::io::Result<()> {
        self.feed(OutFrame::plain(Bytes::from(message.encode().unwrap())))
            .await
    }

    pub async fn send(&mut self, message: &RawMessage) {
        self.try_send(message).await.unwrap();
    }

    /// P1's login pair: a 16-byte flag-0 lead, then the message deflated.
    pub async fn send_login(&mut self, message: &RawMessage) {
        self.feed(OutFrame::empty_lead(Flag::Plain)).await.unwrap();
        self.feed(OutFrame::deflated(Bytes::from(message.encode().unwrap())))
            .await
            .unwrap();
    }

    /// P1's raw pair, as the real client sends its login follow-up: a 16-byte flag-1 lead, then
    /// the message in a flag-0 frame.
    pub async fn send_raw_pair(&mut self, message: &RawMessage) {
        self.feed(OutFrame::empty_lead(Flag::Deflated))
            .await
            .unwrap();
        self.send(message).await;
    }

    /// Raw bytes on the socket, bypassing the frame layer.
    pub async fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        let stream = self.framed.get_mut();
        stream.write_all(bytes).await?;
        stream.flush().await
    }

    /// A flag-0 frame with an arbitrary payload (for malformed-message tests).
    pub async fn send_payload(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.feed(OutFrame::plain(Bytes::copy_from_slice(payload)))
            .await
    }

    /// A flag-1 frame whose payload is deflated on this connection's zlib stream: a payload of
    /// repeated bytes costs a few KiB on the wire whatever its inflated size.
    pub async fn send_deflated_payload(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.feed(OutFrame::deflated(Bytes::copy_from_slice(payload)))
            .await
    }

    /// The next message or the end of the connection, waiting at most `wait`.
    pub async fn read(&mut self, wait: Duration) -> Option<Read> {
        loop {
            if let Some(message) = self.inbox.pop_front() {
                return Some(Read::Message(message));
            }
            let next = tokio::time::timeout(wait, self.framed.next()).await.ok()?;
            match next {
                None | Some(Err(_)) => return Some(Read::Closed),
                Some(Ok(segment)) => {
                    assert!(segment.anomalies.is_empty(), "{:?}", segment.anomalies);
                    for split in split_messages_hinted(segment.payload, &wire::HINTS) {
                        self.inbox
                            .push_back(split.message.expect("server sent a malformed message"));
                    }
                }
            }
        }
    }

    /// The messages of the next frame that holds any, or the end of the connection, waiting at
    /// most `wait`: for tests of what shares a frame. Messages already read off a frame by
    /// [`Client::read`] come one by one.
    pub async fn read_frame_messages(&mut self, wait: Duration) -> Option<Vec<RawMessage>> {
        if let Some(message) = self.inbox.pop_front() {
            return Some(vec![message]);
        }
        loop {
            let next = tokio::time::timeout(wait, self.framed.next()).await.ok()?;
            match next {
                None | Some(Err(_)) => return None,
                Some(Ok(segment)) => {
                    assert!(segment.anomalies.is_empty(), "{:?}", segment.anomalies);
                    let messages: Vec<RawMessage> =
                        split_messages_hinted(segment.payload, &wire::HINTS)
                            .map(|split| split.message.expect("server sent a malformed message"))
                            .collect();
                    if !messages.is_empty() {
                        return Some(messages);
                    }
                }
            }
        }
    }

    /// Reads whatever has already arrived, without waiting; panics when the server closed.
    pub async fn drain(&mut self) -> Vec<RawMessage> {
        let mut seen = Vec::new();
        loop {
            match self.read(Duration::ZERO).await {
                Some(Read::Message(message)) => seen.push(message),
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => return seen,
            }
        }
    }

    /// The next message other than NET_KEEPALIVE; panics on close or timeout.
    pub async fn next(&mut self) -> RawMessage {
        loop {
            match self.read(TIMEOUT).await {
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {}
                // The custom items' string notices every world entry carries
                // (`protocol::custom_item_notices`), which no test waits on.
                Some(Read::Message(message))
                    if message.type_id == wire::WorldLocalizedNotice::TYPE_ID => {}
                // The own counters, told on the world's clock: no test waits on them.
                Some(Read::Message(message)) if counters(&message) => {}
                // The calendar's effects on the players (the day's, the season's and so on),
                // put on at a join by the clock: no test waits on them.
                Some(Read::Message(message)) if calendar_effects(&message) => {}
                Some(Read::Message(message)) if self.mob_chatter(&message) => {}
                Some(Read::Message(message)) if self.badges_aside && badge_payout(&message) => {}
                Some(Read::Message(message)) => return message,
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => panic!("no message within {TIMEOUT:?}"),
            }
        }
    }

    /// Whether `message` is something a shown mob does on its own, or what its hits do to a
    /// player (see [`Client::mobs`]).
    fn mob_chatter(&self, message: &RawMessage) -> bool {
        use libretrvd::world::net_event::{CANCEL_FISHING, DAMAGE_RECEIVED, SET_HEALTH_LOCAL};
        if self.mobs.is_empty() {
            return false;
        }
        let about_mob = || {
            message
                .field(0)
                .and_then(|field| field.value.as_int())
                .and_then(|entity| u64::try_from(entity).ok())
                .is_some_and(|entity| self.mobs.contains(&entity))
        };
        let a_hit = || {
            wire::WorldNetEvent::from_raw(message).is_ok_and(|event| {
                [SET_HEALTH_LOCAL, DAMAGE_RECEIVED, CANCEL_FISHING]
                    .contains(&event.event_name.as_str())
            })
        };
        match message.type_id {
            wire::WorldNetEvent::TYPE_ID => about_mob() || a_hit(),
            wire::WorldEntityUpdate::TYPE_ID => {
                (about_mob() && reading::parse_object_activation(message).is_none())
                    || reading::parse_health_update(message).is_some()
            }
            _ => false,
        }
    }

    /// The next non-keepalive message, which must have type `type_id`.
    pub async fn expect(&mut self, type_id: u32) -> RawMessage {
        let message = self.next().await;
        assert_eq!(
            message.type_id, type_id,
            "expected 0x{type_id:08X}, got 0x{:08X}",
            message.type_id
        );
        message
    }

    /// Waits for the server to close the connection; returns the non-keepalive messages that
    /// came before.
    pub async fn closed(&mut self) -> Vec<RawMessage> {
        let mut seen = Vec::new();
        loop {
            match self.read(TIMEOUT).await {
                Some(Read::Message(message)) => {
                    if message.type_id != wire::NetKeepalive::TYPE_ID {
                        seen.push(message);
                    }
                }
                Some(Read::Closed) => return seen,
                None => panic!("the connection stayed open for {TIMEOUT:?}"),
            }
        }
    }

    /// Asserts the connection is still open and quiet (apart from keepalives) for `wait`.
    pub async fn stays_open(&mut self, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return;
            }
            match self.read(left).await {
                None => return,
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {}
                Some(Read::Message(message)) if self.mob_chatter(&message) => {}
                Some(Read::Message(message)) if self.badges_aside && badge_payout(&message) => {}
                Some(Read::Message(message)) => {
                    panic!("unexpected message 0x{:08X}", message.type_id)
                }
                Some(Read::Closed) => panic!("the server closed the connection"),
            }
        }
    }
}

/// An accepted AS login.
pub struct AsSession {
    pub conn: Client,
    pub resp1: i64,
    /// `AUTH_RESP2` field 1, which the follow-up echoes.
    pub followup: u64,
    /// `AUTH_RESP2` field 2.
    pub resp2_constant: u64,
    /// The `NET_NM` messages up to and with the world assignment, frame by frame.
    pub notices: Vec<Vec<RawMessage>>,
    /// The friends list that follows them.
    pub social: wire::NmSocialList,
    pub assignment: WorldAssignment,
}

/// Whether `message` updates the own counters alone, 0x1F2 and 0x258 (`protocol::metrics_delta`):
/// the seconds in a world move them at each tally flush, every data/metrics.yaml `flush_every_s`.
fn badge_payout(message: &RawMessage) -> bool {
    use libretrvd::world::net_event::{Param, parse_params};
    if let Ok(event) = wire::WorldNetEvent::from_raw(message) {
        let badge_source = || {
            let params = parse_params(&event.params.bytes).unwrap_or_default();
            params.iter().any(|param| {
                matches!(param, Param::Text(text) if text.expose().starts_with(b"collections/badge/"))
            })
        };
        return event.event_name == "OnCompletedBadge"
            || event.event_name == "OnCompletedObjective"
            || (event.event_name == "GrantExperience" && badge_source());
    }
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return false;
    }
    const TRV_MASTERY: u64 = 0x1c4;
    let claim = [
        protocol::STORE_COMPONENT,
        protocol::CLAIMS_COMPONENT,
        TRV_MASTERY,
        protocol::objectives::OBJECTIVES_COMPONENT,
    ];
    let run = message.field(1).and_then(|field| field.value.as_bytes());
    let update = run.and_then(|run| libretrv_entity::UpdateView::parse_lenient(run).ok());
    update.is_some_and(|update| {
        update.wires().next().is_some() && update.wires().all(|wire| claim.contains(&wire))
    })
}

/// Whether `message` changes a holder's effects (0x102) alone and names an effect of the calendar
/// (`CalendarData::effects`).
fn calendar_effects(message: &RawMessage) -> bool {
    use std::sync::LazyLock;
    const EFFECTS_COMPONENT: u64 = 0x102;
    static PATHS: LazyLock<Vec<String>> =
        LazyLock::new(|| libretrvd::world::content::CalendarData::builtin().effects());
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return false;
    }
    let Some(run) = message.field(1).and_then(|field| field.value.as_bytes()) else {
        return false;
    };
    let update = libretrv_entity::UpdateView::parse_lenient(run).ok();
    let effects = update.is_some_and(|update| {
        update.wires().next().is_some() && update.wires().all(|id| id == EFFECTS_COMPONENT)
    });
    let names = |path: &String| {
        run.windows(path.len())
            .any(|bytes| bytes == path.as_bytes())
    };
    effects && PATHS.iter().any(names)
}

fn counters(message: &RawMessage) -> bool {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return false;
    }
    let run = message.field(1).and_then(|field| field.value.as_bytes());
    let update = run.and_then(|run| libretrv_entity::UpdateView::parse_lenient(run).ok());
    let counter = |id| [protocol::METRICS_COMPONENT, protocol::SOULS_COMPONENT].contains(&id);
    update.is_some_and(|update| update.wires().next().is_some() && update.wires().all(counter))
}

/// AS handshake with `version`; returns whether the server accepted it (field 0 present).
pub async fn as_handshake(conn: &mut Client, version: &str) -> bool {
    conn.send(&auth_handshake(version)).await;
    let ack = conn.expect(wire::AuthHandshakeAck::TYPE_ID).await;
    ack.field(0).is_some()
}

/// Handshake and login on a new AS connection, then the follow-up and the `NET_NM` messages up
/// to the world assignment. `Err` holds the connection when the server refused the login (closed
/// without answering).
pub async fn as_login(harness: &Harness, glyph: u64, email: &str) -> Result<AsSession, Client> {
    as_login_naming(harness, glyph, email, None).await
}

/// [`as_login`], `name` typed at the name prompt.
pub async fn as_login_naming(
    harness: &Harness,
    glyph: u64,
    email: &str,
    name: Option<&str>,
) -> Result<AsSession, Client> {
    let ticket = ticket(glyph, email);
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await, "version refused");
    conn.send_login(&auth_login(glyph, &ticket)).await;
    let first = match conn.read(TIMEOUT).await {
        Some(Read::Message(message)) => message,
        Some(Read::Closed) => return Err(conn),
        None => panic!("no answer to AUTH_LOGIN"),
    };
    assert_eq!(first.type_id, wire::AuthResp1::TYPE_ID);
    let resp1 = wire::AuthResp1::from_raw(&first).unwrap().resp1_token;
    let resp2 = conn.expect(wire::AuthResp2::TYPE_ID).await;
    let resp2 = wire::AuthResp2::from_raw(&resp2).unwrap();
    let (followup, resp2_constant) = (
        resp2.followup_token.expect("AUTH_RESP2 field 1"),
        resp2.unknown_2.expect("AUTH_RESP2 field 2"),
    );
    // The official AS sends no NET_NM before the follow-up.
    conn.stays_open(Duration::from_millis(100)).await;
    conn.send_raw_pair(&login_followup(glyph, followup)).await;
    let mut notices = Vec::new();
    let assignment = loop {
        let frame = conn
            .read_frame_messages(TIMEOUT)
            .await
            .expect("the NET_NM messages of the login");
        let assignment = frame.iter().find_map(reading::parse_world_assignment);
        for message in &frame {
            assert_eq!(message.type_id, wire::NetNm::TYPE_ID, "only NET_NM");
            let prompt = wire::NetNmInner::NmRequestName(wire::NmRequestName::default());
            if wire::NetNm::from_raw(message).unwrap().inner() == Ok(prompt) {
                let name = name.expect("a name for the name prompt");
                let typed = libretrv_client::choices::chosen_name(name);
                conn.send(&typed).await;
            }
        }
        notices.push(frame);
        if let Some(assignment) = assignment {
            break assignment;
        }
    };
    // The friends list, in a frame of its own after the world's (crate::friends).
    let frame = conn
        .read_frame_messages(TIMEOUT)
        .await
        .expect("the friends list of the login");
    let [list] = &frame[..] else {
        panic!("the friends list alone in its frame");
    };
    let Ok(wire::NetNmInner::NmSocialList(social)) = wire::NetNm::from_raw(list).unwrap().inner()
    else {
        panic!("not the friends list");
    };
    // The profanity filter's word list, in a frame of its own (crate::moderation).
    let frame = conn
        .read_frame_messages(TIMEOUT)
        .await
        .expect("the word list of the login");
    let [list] = &frame[..] else {
        panic!("the word list alone in its frame");
    };
    let Ok(wire::NetNmInner::NmWordList(words)) = wire::NetNm::from_raw(list).unwrap().inner()
    else {
        panic!("not the word list");
    };
    assert_eq!(words.language, "en");
    Ok(AsSession {
        conn,
        resp1,
        followup,
        resp2_constant,
        notices,
        social,
        assignment,
    })
}

/// A world login that went through.
pub struct WorldSession {
    pub conn: Client,
    pub login_finished: i64,
}

/// World handshake and login. `Err` holds the connection and the last message (a refusing
/// ack or a failed `WORLD_LOGIN_FINISHED`) when refused.
pub async fn world_login_flow(
    addr: SocketAddr,
    glyph: u64,
    email: &str,
    resp1: i64,
    nonce: i64,
) -> Result<WorldSession, (Client, RawMessage)> {
    let ticket = ticket(glyph, email);
    let mut conn = Client::connect(addr).await;
    conn.send(&world_handshake(glyph, email)).await;
    let ack = conn.expect(wire::WorldHandshakeAck::TYPE_ID).await;
    if ack.field(0).is_none() {
        return Err((conn, ack));
    }
    conn.send(&RawMessage::empty(wire::WorldHandshakeDone::TYPE_ID))
        .await;
    let pre = conn.expect(wire::WorldPreChallenge::TYPE_ID).await;
    assert_eq!(
        wire::WorldPreChallenge::from_raw(&pre)
            .unwrap()
            .unknown_0
            .as_ref(),
        protocol::PRE_CHALLENGE_FIELD_0
    );
    // The real client answers with the login pair only.
    conn.send_login(&world_login(glyph, resp1, nonce, &ticket))
        .await;
    let finished = conn.expect(wire::WorldLoginFinished::TYPE_ID).await;
    let typed = wire::WorldLoginFinished::from_raw(&finished).unwrap();
    // The client fails the login on any result code but 0 (`protocol::world_login_refused`).
    if typed.status.as_ref().is_some_and(|status| status.code != 0) {
        return Err((conn, finished));
    }
    Ok(WorldSession {
        conn,
        login_finished: typed.login_finished_token,
    })
}

/// The map-data connection up to its acknowledgement; `Err` holds the connection when the server
/// closed it at once. The map data follows once the world connection has sent `WORLD_DATA`.
pub async fn mapdata_flow(
    addr: SocketAddr,
    glyph: u64,
    nonce: i64,
    token: i64,
) -> Result<Client, Client> {
    let mut conn = Client::connect(addr).await;
    conn.send(&post_login_ack(glyph, nonce, token)).await;
    match conn.read(TIMEOUT).await {
        Some(Read::Message(message)) => {
            assert_eq!(message.type_id, wire::WorldPostLoginAckAck::TYPE_ID);
            let ack = wire::WorldPostLoginAckAck::from_raw(&message).unwrap();
            assert!(ack.unknown_0, "{{0: 1}}");
            Ok(conn)
        }
        Some(Read::Closed) => Err(conn),
        None => panic!("no answer to WORLD_POST_LOGIN_ACK"),
    }
}

/// Reads another player's arrival: `(entity, position, class)`.
pub async fn expect_arrival(conn: &mut Client) -> (u64, [f32; 3], Option<i64>) {
    let message = conn.expect(wire::WorldPlayerFullData::TYPE_ID).await;
    let shown = reading::parse_player_full_data(&message).expect("a player");
    (
        shown.entity,
        shown.position.expect("a position"),
        shown.class,
    )
}

/// Reads a system line on the AS connection: its text.
pub async fn expect_system_line(conn: &mut Client) -> String {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    reading::parse_system_line(&message).expect("a system line")
}

/// Reads a player's chat line on the AS connection.
pub async fn expect_player_line(conn: &mut Client) -> reading::PlayerLine {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    reading::parse_player_line(&message).expect("a player line")
}

/// The player line `text` from `sender` on `channel`.
pub fn said(sender: &str, text: &str, channel: &str) -> reading::PlayerLine {
    reading::PlayerLine {
        sender: sender.to_owned(),
        text: text.to_owned(),
        channel: channel.to_owned(),
    }
}

/// Reads `count` mob births: `(entity, asset path, position)` each, in order.
pub async fn expect_mobs(conn: &mut Client, count: usize) -> Vec<(u64, String, [f32; 3])> {
    expect_births(conn, count)
        .await
        .into_iter()
        .map(|birth| (birth.entity, birth.asset_path, birth.position))
        .collect()
}

/// A mob's birth as a test client reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Birth {
    pub entity: u64,
    pub asset_path: String,
    /// Where its transform puts it.
    pub position: [f32; 3],
    /// The override list, field 1.
    pub overrides: Vec<u8>,
}

/// Reads `count` mob births, in order, and remembers the mobs (see [`Client::mobs`]).
pub async fn expect_births(conn: &mut Client, count: usize) -> Vec<Birth> {
    let mut births = Vec::new();
    for _ in 0..count {
        let message = conn.expect(wire::WorldSpawnEntity::TYPE_ID).await;
        let mob = reading::parse_object_spawn(&message).expect("a mob");
        conn.mobs.insert(mob.entity);
        let overrides = message
            .field(1)
            .and_then(|field| field.value.as_bytes())
            .expect("an override list")
            .to_vec();
        births.push(Birth {
            entity: mob.entity,
            asset_path: mob.asset_path.expect("an asset path"),
            position: mob.position.expect("a position"),
            overrides,
        });
    }
    births
}

/// Reads `count` activation updates: their entities, in order.
pub async fn expect_activations(conn: &mut Client, count: usize) -> Vec<u64> {
    let mut entities = Vec::new();
    for _ in 0..count {
        let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
        entities.push(
            reading::parse_object_activation(&message)
                .expect("an activation")
                .0,
        );
    }
    entities
}

/// Reads `count` despawned objects: their entities, in order.
pub async fn expect_despawns(conn: &mut Client, count: usize) -> Vec<u64> {
    let mut entities = Vec::new();
    for _ in 0..count {
        let message = conn.expect(wire::WorldEntityPosition::TYPE_ID).await;
        let entity = reading::parse_object_despawn(&message).expect("an entity");
        conn.mobs.remove(&entity);
        entities.push(entity);
    }
    entities
}

/// Reads another player's class switch: `(entity, class)`.
pub async fn expect_class_update(conn: &mut Client) -> (u64, i64) {
    let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    reading::parse_class_update(&message).expect("a class update")
}

/// Reads another player's departure: its entity.
pub async fn expect_departure(conn: &mut Client) -> u64 {
    let message = conn.expect(wire::WorldPlayerRemoved::TYPE_ID).await;
    reading::parse_player_removed(&message).expect("an entity")
}

/// Reads a transform update: `(entity, position, velocity)`, after the `SetVelocity` of the same
/// entity that goes before it when its velocity changed.
pub async fn expect_moved(conn: &mut Client) -> (u64, [f32; 3], Option<[f32; 3]>) {
    let mut message = conn.next().await;
    let mut told = None;
    if message.type_id == wire::WorldNetEvent::TYPE_ID {
        let (entity, name, _) = server_event(&message);
        assert_eq!(name, "SetVelocity", "a velocity before the transform");
        told = Some(entity);
        message = conn.next().await;
    }
    let moved = reading::parse_transform_update(&message).expect("a transform update");
    if let Some(entity) = told {
        assert_eq!(
            entity, moved.0,
            "the velocity and the transform of one entity"
        );
    }
    moved
}

/// A server net event: `(actor, name, params)`, the actor checked to travel as a wire-3 varint.
pub fn server_event(
    message: &RawMessage,
) -> (u64, String, Vec<libretrvd::world::net_event::Param>) {
    let event = wire::WorldNetEvent::from_raw(message).unwrap();
    assert_eq!(
        message.field(0).unwrap().wire,
        3,
        "the actor as a wire-3 varint"
    );
    let params = libretrvd::world::net_event::parse_params(&event.params.bytes).unwrap();
    (event.entity_id, event.event_name, params)
}

/// Reads the class-switch reply: `PlayInitSound(class)`, `OnClassChangeComplete()`,
/// `OnSubclassChangeComplete(-1)` (a class with no subclass), all on `entity`; returns the class.
pub async fn expect_class_reply(conn: &mut Client, entity: u64) -> i64 {
    use libretrvd::world::net_event::Param;
    let sound = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    let (actor, name, params) = server_event(&sound);
    assert_eq!((actor, name.as_str()), (entity, "PlayInitSound"));
    let [Param::Int(class)] = params[..] else {
        panic!("PlayInitSound params {params:?}");
    };
    let done = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    assert_eq!(
        server_event(&done),
        (entity, "OnClassChangeComplete".to_owned(), vec![])
    );
    let sub = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    assert_eq!(
        server_event(&sub),
        (
            entity,
            "OnSubclassChangeComplete".to_owned(),
            vec![Param::Int(-1)]
        )
    );
    class
}

/// `WORLD_NET_EVENT` `SetClass` as the real client sends it: params (int class, uint 0), field
/// 4 = 10.
pub fn set_class(actor: u64, class: i64) -> RawMessage {
    wire::WorldNetEvent {
        entity_id: actor,
        params: libretrv_codec::Blob::new(
            "NetEventParams",
            libretrvd::world::net_event::set_class_params(class),
        ),
        event_name: libretrvd::world::net_event::SET_CLASS.to_owned(),
        event_constant: Some(libretrvd::world::net_event::SET_CLASS_CONSTANT),
        ..Default::default()
    }
    .to_raw()
}

/// `WORLD_NET_EVENT` `MovementUpdate` as the real client sends it: position, a fixed velocity,
/// the client's clock `time` and the interval since the last one; field 4 = 28.
pub fn movement_update(actor: u64, at: [f32; 3], time: f64) -> RawMessage {
    movement_update_with(actor, at, [0.5, 0.0, -0.5], time)
}

/// [`movement_update`] with a velocity of the caller's.
pub fn movement_update_with(actor: u64, at: [f32; 3], velocity: [f32; 3], time: f64) -> RawMessage {
    let update = libretrvd::world::net_event::MovementUpdate {
        position: at,
        velocity,
        time,
        interval: 0.205,
    };
    wire::WorldNetEvent {
        entity_id: actor,
        params: libretrv_codec::Blob::new(
            "NetEventParams",
            libretrvd::world::net_event::movement_update_params(&update),
        ),
        event_name: libretrvd::world::net_event::MOVEMENT_UPDATE.to_owned(),
        event_constant: Some(libretrvd::world::net_event::MOVEMENT_CONSTANT),
        ..Default::default()
    }
    .to_raw()
}

/// Reads the `Confirm` of a `MovementUpdate`: its time. The first one's comes after the
/// `OnLoginBonus`.
pub async fn expect_confirm(conn: &mut Client, entity: u64) -> f64 {
    use libretrvd::world::net_event::Param;
    let message = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    let (mut actor, mut name, mut params) = server_event(&message);
    if name == "OnLoginBonus" {
        let message = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
        (actor, name, params) = server_event(&message);
    }
    assert_eq!((actor, name.as_str()), (entity, "Confirm"));
    let [Param::F64(time)] = params[..] else {
        panic!("Confirm params {params:?}");
    };
    time
}

/// A player in game.
pub struct Player {
    pub glyph: u64,
    /// The friends list of its login.
    pub social: wire::NmSocialList,
    pub as_conn: Client,
    pub world: Client,
    pub mapdata: Client,
    pub entity: u64,
    pub assignment: WorldAssignment,
    /// The `WORLD_LOCAL_PLAYER_LOADED` that brought it in, its own entity in field 2.
    pub loaded: RawMessage,
}

/// Logs `glyph` in and walks it into the hub, as the real client did in S1.
pub async fn enter(harness: &Harness, glyph: u64, email: &str, nonce: i64) -> Player {
    enter_naming(harness, glyph, email, nonce, None).await
}

/// [`enter`], `name` typed at the login's name prompt.
pub async fn enter_naming(
    harness: &Harness,
    glyph: u64,
    email: &str,
    nonce: i64,
    name: Option<&str>,
) -> Player {
    let session = as_login_naming(harness, glyph, email, name)
        .await
        .unwrap_or_else(|_| panic!("login refused"));
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, email, session.resp1, nonce)
        .await
        .unwrap_or_else(|_| panic!("world login refused"));
    let mut mapdata = mapdata_flow(addr, glyph, nonce, world.login_finished)
        .await
        .unwrap_or_else(|_| panic!("map-data login refused"));
    let mut conn = world.conn;
    conn.badges_aside = harness.badges_aside;
    conn.send(
        &wire::WorldChannelJoin {
            channel_id: Some(session.assignment.world_id),
            unknown_fields: Vec::new(),
        }
        .to_raw(),
    )
    .await;
    conn.send(
        &wire::WorldChannelJoin2 {
            draw_distance: 192,
            unknown_fields: Vec::new(),
        }
        .to_raw(),
    )
    .await;
    conn.expect(wire::WorldData::TYPE_ID).await;
    // The map data follows WORLD_DATA, and WORLD_READY the map data, as in S1.
    mapdata.expect(wire::WorldMapData::TYPE_ID).await;
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    // The world's clock comes before the services and the own line.
    conn.expect(wire::World004dba16::TYPE_ID).await;
    let loaded = conn.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    let entity = reading::parse_local_player_loaded(&loaded).unwrap();
    assert_ne!(entity, 0);
    // The respawn gate open follows the own line.
    let gate = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    assert_eq!(reading::parse_respawn_gate(&gate), Some(true));
    Player {
        glyph,
        social: session.social,
        as_conn: session.conn,
        world: conn,
        mapdata,
        entity,
        assignment: session.assignment,
        loaded,
    }
}
