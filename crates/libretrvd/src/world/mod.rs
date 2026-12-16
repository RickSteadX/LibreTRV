//! World instances: one per world in the store, each listening on every `listen.world` address
//! at `world.port_base` plus its slot (slots follow world ids, from 0).
//!
//! A world port takes two kinds of connection, told apart by their first message (OBSERVED: the
//! client opens its map-data connection to the world connection's own IP and port,
//! docs/research/s1-capture-results.md section 4.1): `WORLD_HANDSHAKE` starts a game connection,
//! `WORLD_POST_LOGIN_ACK` a map-data connection, anything else is closed.
//!
//! The game connection runs the world handshake, login, channel join and entry, then keeps the
//! player in game: everything about the world goes through the world host (the `host` module),
//! which runs libretrv-world's registry on the store thread. The map-data connection checks the
//! account, nonce and token of the world login, answers `WORLD_POST_LOGIN_ACK_ACK` and the map
//! data, pings the client, and follows the game connection
//! ([`crate::protocol::MAP_DATA_LIFETIME`]). Neither sends keepalives: the official server sends
//! them on the AS only. What both send during the entry comes from the hub entry
//! ([`content::HubEntry`]).

pub(crate) mod actions;
pub(crate) mod build;
pub mod classes;
pub mod columns;
pub mod content;
mod game;
pub(crate) mod host;
mod inbox;
mod inventory;
mod mapdata;
pub mod net_event;
pub mod ops;
pub(crate) mod puppets;
pub mod shop;
pub(crate) mod stamp;
pub mod tables;
mod walker;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_store::{AccountId, World, WorldId, WorldKind};
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{ServedWorlds, SessionId};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, debug, info, info_span};

use crate::net::{Conn, ConnError, ConnPermit, lock, peer_ip};
use crate::server::{Shared, spawn_accept};
use crate::sessions::Session;
use crate::store_actor::WorldHandle;
use crate::type_name;
use crate::world::content::EntryContext;
use crate::world::host::HostedWorld;
use crate::world_threads::{Seats, WorldThread};

/// How long after its `EquipItem` of gear a player's answer comes, at the least (ours, within the
/// official 47 to 190 ms, OBSERVED, docs/research/gear-inventory.md section 3.1). The client's
/// item tooltip keeps the item it shows by pointer (FACT, `FUN_14039a9f0`, `FUN_1403a1730`), and an
/// answer in that frame crashed the real client (docs/research/client-crashes.md section 8).
pub const EQUIP_ANSWER_DELAY: std::time::Duration = std::time::Duration::from_millis(100);

/// The world listen addresses and port plan.
#[derive(Debug, Clone)]
pub(crate) struct WorldNet {
    pub(crate) ips: Vec<IpAddr>,
    pub(crate) port_base: u16,
    pub(crate) public_address: String,
}

/// A world listener could not be bound.
#[derive(Debug, thiserror::Error)]
#[error("cannot listen on {addr}: {source}")]
pub(crate) struct BindError {
    /// The address.
    pub(crate) addr: SocketAddr,
    /// The error.
    #[source]
    pub(crate) source: io::Error,
}

/// The listeners of one instance, bound before the instance starts.
pub(crate) struct BoundPorts {
    listeners: Vec<TcpListener>,
    port: u16,
    addrs: Vec<SocketAddr>,
}

/// One running world.
pub(crate) struct Instance {
    pub(crate) world: World,
    pub(crate) slot: u16,
    pub(crate) port: u16,
    pub(crate) addrs: Vec<SocketAddr>,
    /// The block players appear on, from libretrv-world's instance (PROVISIONAL, crate::protocol);
    /// an admin's `world.regen` moves it ([`Instance::remake`]).
    spawn: Mutex<[i32; 3]>,
    /// The world clock its players' `MovementUpdate`, `Ping` and time synchronizations use, which
    /// the world host reads for the spawns that carry the world's time (a mob's bullet).
    pub(crate) clock: Arc<actions::WorldClock>,
    /// What a player entering the world gets: the hub entry, the geode hub's in the geode hub,
    /// or for an adventure world of a tier the entry made from the hub's
    /// ([`content::HubEntry::adventure`], [`adventure_entry`]); an admin's `world.regen` makes it
    /// anew ([`Instance::remake`]).
    entry: Mutex<Arc<content::HubEntry>>,
    /// Whether the world's terrain is map columns the world host encodes: the hub with the entry's
    /// map columns, the geode hub, an adventure world of a tier. Its map-data connections ask the
    /// host for the entry's map data (`crate::world::host::WorldHost::entry_map_data`).
    pub(crate) columns: bool,
    /// The world's portal key, its `WORLD_DATA` f10, which a world change's `WORLD_TRANSFER`
    /// names (OBSERVED, docs/research/w1-world-change-and-atlas.md section 2), the geode hub's
    /// [`crate::protocol::GEODE_PORTAL_KEY`] (OBSERVED its transfer's); empty without one.
    pub(crate) portal_key: String,
    /// For a club's world, its club (`crate::clubs`).
    pub(crate) club: Option<libretrv_world::clubs::ClubId>,
    /// The services its entry adds to the hub's: a club's world's (`WorldHost::club_services`),
    /// kept for its entry made anew ([`Instance::reshow_club`]).
    services: Vec<content::ServiceEntity>,
    /// For a club's world, its terraformed zones (`libretrv_world::terraform`), which its entry's
    /// definition lists; a terraform changes them ([`Instance::terraformed`]).
    terraformed: Mutex<Vec<libretrv_world::club_world::ClubZone>>,
    /// Cancelled when the world stops being served ([`WorldManager::stop`]), and at shutdown.
    stop: CancellationToken,
    /// Its listeners' accept tasks.
    accepts: Mutex<Vec<JoinHandle<()>>>,
    /// Where its jobs and movement go: its world thread (`crate::world_threads`).
    pub(crate) host: WorldHandle,
    /// That thread, stopped after the world ([`WorldManager::stop`],
    /// [`WorldManager::stop_threads`]).
    thread: Mutex<Option<WorldThread>>,
    /// Whether no player has entered it yet since it was served: its first entry counts it made
    /// for that join ([`Instance::adventure2_touch`]; ours, a world served again after a restart
    /// counted so too).
    fresh: std::sync::atomic::AtomicBool,
}

impl Instance {
    /// The world's id on the wire: in `NM_WORLD_INFO`, its chat channels and the client's
    /// `WORLD_CHANNEL_JOIN` ([`crate::protocol::wire_world_id`]).
    pub(crate) fn wire_world_id(&self) -> i64 {
        crate::protocol::wire_world_id(self.world.id.0)
    }

    /// The entry context of a player with `entity` from `session`: in an adventure2 world with
    /// its file's `entry.welcome`, and its notices last where its `entry.notices` says so for an
    /// arrival from a world of another portal key ([`Session::left`]).
    pub(crate) fn entry(&self, session: &Session, entity: u64) -> EntryContext {
        let mut context = EntryContext::new(
            self.world.id.0,
            self.world.name.clone(),
            self.world.kind,
            session.account.id.0,
            session.glyph(),
            entity,
            self.spawn(),
        );
        if let Some(file) = self.adventure2_file() {
            use libretrv_world::worlds::adventure2::Notices;
            let switched = !self.portal_key.is_empty() && session.left() == self.portal_key;
            context.welcome = file.entry.welcome;
            context.notices_last = file.entry.notices == Notices::BySource && !switched;
        }
        context
    }

    /// Its adventure2 file, if it is an adventure2 world.
    fn adventure2_file(&self) -> Option<&'static libretrv_world::worlds::Adventure2> {
        let tier = libretrv_world::worlds::TierWorld::of_row(&self.world)?;
        match tier.realm {
            libretrv_world::worlds::Realm::Adventure2(key) => Some(key.file()),
            _ => None,
        }
    }

    /// Its `NM_WORLD_INFO` f6: an adventure2 world's level where its file says so
    /// ([`crate::protocol::WorldInfo::level`]), else none.
    pub(crate) fn info_level(&self) -> Option<i32> {
        let file = self.adventure2_file()?;
        let tier = libretrv_world::worlds::TierWorld::of_row(&self.world)?;
        let by_level = file.scenario.info_f6.as_deref() == Some(INFO_F6_LEVEL);
        by_level.then(|| i32::from(tier.tier.get()))
    }

    /// The own update of the frame after `WORLD_LOCAL_PLAYER_LOADED` of `account`'s entry as its
    /// entity `own`, in an adventure2 world whose file's `entry.touch` asks for it: 0x36 {f1
    /// true} and 0x2F0 {f0 the recent worlds, this one appended at the world's first entry, f1
    /// {f2 now, f3 1.0}} (OBSERVED, notes/water/travel-entry.md sections 5 and 9; notes/gems/build.md
    /// C8; f2 now ours). The recent worlds are the delves' rolling list
    /// (`crate::delves::Desk::entered`).
    pub(crate) fn adventure2_touch(
        &self,
        shared: &Shared,
        account: AccountId,
        own: u64,
    ) -> Option<libretrv_codec::RawMessage> {
        self.adventure2_file().filter(|file| file.entry.touch)?;
        let fresh = self.fresh.swap(false, std::sync::atomic::Ordering::Relaxed);
        let len = crate::world::host::delves::data().throttle_touch.list_len;
        let worlds = match fresh {
            true => shared.delves.entered(account, self.wire_world_id(), len),
            false => shared.delves.recent(account),
        };
        let at = crate::protocol::filetime(crate::tower::now_ms());
        let made = Some((worlds.as_slice(), at, RECENT_LEVEL));
        Some(crate::world::host::geode::entry::touch(own, made))
    }

    /// The block players appear on.
    pub(crate) fn spawn(&self) -> [i32; 3] {
        *lock(&self.spawn)
    }

    /// What a player entering the world gets now.
    pub(crate) fn current_entry(&self) -> Arc<content::HubEntry> {
        Arc::clone(&lock(&self.entry))
    }

    /// The players who enter from now on get `entry` (a delve's, `crate::world::host::delves`).
    pub(crate) fn set_entry(&self, entry: content::HubEntry) {
        *lock(&self.entry) = Arc::new(entry);
    }

    /// The world made anew (an admin's `world.regen`): `world`'s row with its new seed, whose
    /// players appear on `spawn`; the players who enter from now on get the entry made from it.
    pub(crate) fn remake(
        &self,
        shared: &Shared,
        world: &World,
        spawn: [i32; 3],
        dungeon_map: Option<&[u8]>,
    ) {
        *lock(&self.entry) = adventure_entry(shared, world, spawn, dungeon_map, (None, None), None);
        *lock(&self.spawn) = spawn;
    }

    /// A club's world's entry made anew with its club as the book holds it now (after a rename:
    /// its name, `crate::clubs::world_shown`); the players who enter from now on get
    /// it. Nothing for another world.
    pub(crate) fn reshow_club(&self, shared: &Shared) {
        let terraformed = lock(&self.terraformed).clone();
        let Some(club) = crate::clubs::world_shown(shared, &self.world, &terraformed) else {
            return;
        };
        let entry = adventure_entry(
            shared,
            &self.world,
            self.spawn(),
            None,
            (None, None),
            Some(&club),
        );
        *lock(&self.entry) = with_services(entry, &self.services, self.world.kind);
    }

    /// A club's world's zones terraformed: `zones` now (`libretrv_world::terraform`), which the
    /// players who enter from now on get ([`Instance::reshow_club`]).
    pub(crate) fn terraformed(
        &self,
        shared: &Shared,
        zones: Vec<libretrv_world::club_world::ClubZone>,
    ) {
        *lock(&self.terraformed) = zones;
        self.reshow_club(shared);
    }
}

/// `entry` with `services` sent after its own, a club's world's (`WorldHost::club_services`), and
/// without the hub's services a world of `kind` leaves out
/// ([`crate::protocol::clubs::hub_services_left_out`]).
fn with_services(
    entry: Arc<content::HubEntry>,
    services: &[content::ServiceEntity],
    kind: WorldKind,
) -> Arc<content::HubEntry> {
    let left_out = crate::protocol::clubs::hub_services_left_out(kind);
    if services.is_empty() && left_out.is_empty() {
        return entry;
    }
    let entry = (*entry).clone().without_services(left_out);
    Arc::new(entry.with_services(services.to_vec()))
}

/// The running instances.
pub(crate) struct WorldManager {
    net: WorldNet,
    instances: Mutex<Vec<Arc<Instance>>>,
    /// Slots of worlds that exist but are not served (they could not be loaded), kept free so
    /// that the other worlds keep their ports across restarts.
    reserved: Mutex<Vec<u16>>,
    creating: tokio::sync::Mutex<()>,
    /// Held to read by a world change from its target's choice to its assignment, and to write
    /// by an idle world's stop, which so never stops a world a player is on its way to
    /// (`crate::travel::end_idle_worlds`).
    idle: tokio::sync::RwLock<()>,
    /// Which world each player is in, by session, with its account: where the jobs that concern
    /// it go ([`WorldManager::of_session`], [`WorldManager::of_account`]).
    present: Mutex<HashMap<SessionId, (AccountId, Arc<Instance>)>>,
    /// The accounts' seats (`crate::world_threads`).
    pub(crate) seats: Seats,
    /// The worlds served, which every host's registry reads (`libretrv_world::ServedWorlds`).
    served: ServedWorlds,
}

impl WorldManager {
    pub(crate) fn new(net: WorldNet, served: ServedWorlds) -> Self {
        Self {
            net,
            instances: Mutex::new(Vec::new()),
            reserved: Mutex::new(Vec::new()),
            creating: tokio::sync::Mutex::new(()),
            idle: tokio::sync::RwLock::new(()),
            present: Mutex::new(HashMap::new()),
            seats: Seats::default(),
            served,
        }
    }

    /// `session`'s player of `account` entered `instance`.
    pub(crate) fn entered(&self, session: SessionId, account: AccountId, instance: &Arc<Instance>) {
        lock(&self.present).insert(session, (account, Arc::clone(instance)));
    }

    /// `session`'s player left its world.
    pub(crate) fn left(&self, session: SessionId) {
        lock(&self.present).remove(&session);
    }

    /// The world `account`'s player is in, with its session.
    pub(crate) fn of_account(&self, account: AccountId) -> Option<(SessionId, Arc<Instance>)> {
        lock(&self.present)
            .iter()
            .find(|(_, (of, _))| *of == account)
            .map(|(session, (_, instance))| (*session, Arc::clone(instance)))
    }

    /// The served world `world`.
    pub(crate) fn get(&self, world: WorldId) -> Option<Arc<Instance>> {
        lock(&self.instances)
            .iter()
            .find(|instance| instance.world.id == world)
            .cloned()
    }

    /// The thread of every served world, each once (with the store in memory, the store thread
    /// alone): for the jobs that concern every world.
    pub(crate) fn hosts(&self) -> Vec<WorldHandle> {
        self.hosts_of(|_| true)
    }

    /// The thread of every served world `pick` takes, each once: for the world watch's chores,
    /// which wake no thread that holds no world they concern (`crate::travel::watch_worlds`).
    pub(crate) fn hosts_of(&self, pick: impl Fn(&Instance) -> bool) -> Vec<WorldHandle> {
        let mut hosts: Vec<WorldHandle> = Vec::new();
        for instance in self.all().into_iter().filter(|instance| pick(instance)) {
            if !hosts.iter().any(|host| host.same_thread(&instance.host)) {
                hosts.push(instance.host.clone());
            }
        }
        hosts
    }

    /// Stops every world's thread after its queue, writing its world: at shutdown, once the
    /// connections are gone and their leaves queued.
    pub(crate) async fn stop_threads(&self) {
        let threads: Vec<WorldThread> = self
            .all()
            .iter()
            .filter_map(|instance| lock(&instance.thread).take())
            .collect();
        let stops = threads.into_iter().map(WorldThread::shutdown);
        futures::future::join_all(stops).await;
    }

    /// Keeps `slot` free: its world exists but is not served.
    pub(crate) fn reserve(&self, slot: u16) {
        lock(&self.reserved).push(slot);
    }

    /// The address world assignments carry.
    pub(crate) fn public_address(&self) -> &str {
        &self.net.public_address
    }

    /// The lock between world changes and idle worlds' stops ([`WorldManager`]'s `idle`).
    pub(crate) fn idle_lock(&self) -> &tokio::sync::RwLock<()> {
        &self.idle
    }

    /// Whether `world` stopped idle and waits for its next load
    /// (`libretrv_world::ServedWorlds::stopped`).
    pub(crate) fn stopped(&self, world: WorldId) -> bool {
        self.served.stopped(world)
    }

    /// The worlds a player is in.
    pub(crate) fn occupied(&self) -> BTreeSet<WorldId> {
        let present = lock(&self.present);
        present
            .values()
            .map(|(_, instance)| instance.world.id)
            .collect()
    }

    /// Serializes `world.create` requests, so two cannot take the same slot.
    pub(crate) fn creation_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.creating
    }

    /// The hub that world assignments name: the newest served hub, which took over from the
    /// expired ones (`world.lifetime`, [`crate::travel::live_hub`]), never an overflow hub made
    /// beside a full one (`limits.world_players`).
    pub(crate) fn hub(&self) -> Option<Arc<Instance>> {
        lock(&self.instances)
            .iter()
            .filter(|instance| instance.world.kind == WorldKind::Hub && !instance.world.overflow)
            .max_by_key(|instance| instance.world.id)
            .cloned()
    }

    /// Every instance, in slot order.
    pub(crate) fn all(&self) -> Vec<Arc<Instance>> {
        let mut all = lock(&self.instances).clone();
        all.sort_by_key(|instance| instance.slot);
        all
    }

    /// Binds the lowest free slot whose port no other program holds, for a new world. There is
    /// no limit on worlds but the port numbers: `None` once every port from `port_base` to 65535
    /// is taken. The caller holds [`Self::creation_lock`].
    pub(crate) async fn bind_next(&self) -> Option<Result<(u16, BoundPorts), BindError>> {
        let mut used: Vec<u16> = lock(&self.instances)
            .iter()
            .map(|instance| instance.slot)
            .collect();
        used.extend(lock(&self.reserved).iter().copied());
        let last = if self.net.port_base == 0 {
            u16::MAX
        } else {
            u16::MAX - self.net.port_base
        };
        for slot in (0..=last).filter(|slot| !used.contains(slot)) {
            match self.bind(slot).await {
                // Another program's socket, such as an outbound connection's ephemeral port
                // (deploy/sysctl.d/trvd.conf keeps them off the world ports): the next one.
                Err(error)
                    if self.net.port_base != 0
                        && error.source.kind() == io::ErrorKind::AddrInUse =>
                {
                    debug!(%error, "a world port is held elsewhere; trying the next");
                }
                bound => return Some(bound.map(|bound| (slot, bound))),
            }
        }
        None
    }

    /// Binds every world address for `slot`. With `port_base` 0 the first address gets a free
    /// port from the OS and the others bind that same port, so the world assignment's port is
    /// right for each of them.
    pub(crate) async fn bind(&self, slot: u16) -> Result<BoundPorts, BindError> {
        let mut port = if self.net.port_base == 0 {
            0
        } else {
            self.net.port_base.saturating_add(slot)
        };
        let mut listeners = Vec::with_capacity(self.net.ips.len());
        let mut addrs = Vec::with_capacity(self.net.ips.len());
        for ip in &self.net.ips {
            let addr = SocketAddr::new(*ip, port);
            let listener = TcpListener::bind(addr)
                .await
                .map_err(|source| BindError { addr, source })?;
            let bound = listener
                .local_addr()
                .map_err(|source| BindError { addr, source })?;
            port = bound.port();
            addrs.push(bound);
            listeners.push(listener);
        }
        Ok(BoundPorts {
            listeners,
            port,
            addrs,
        })
    }

    /// Starts an instance of `hosted`'s world, whose players appear on `spawn`, on bound ports.
    pub(crate) fn start(
        &self,
        shared: &Arc<Shared>,
        hosted: HostedWorld,
        spawn: [i32; 3],
        slot: u16,
        bound: BoundPorts,
        thread: WorldThread,
    ) -> Arc<Instance> {
        let HostedWorld {
            world,
            dungeon_map,
            level,
            services,
            map,
            pinnacle,
            terraformed,
            ..
        } = hosted;
        let club = crate::clubs::world_shown(shared, &world, &terraformed);
        let geode = shared
            .geode_entry
            .as_ref()
            .filter(|_| world.kind == WorldKind::GeodeHub);
        let entry = match (&map, geode) {
            (Some(map), _) => minigame_entry(&shared.hub_entry, &world, spawn, map),
            // The geode hub's entry as captured, as the hub's is.
            (None, Some(geode)) => Arc::clone(geode),
            (None, None) => adventure_entry(
                shared,
                &world,
                spawn,
                dungeon_map.as_deref(),
                (level, pinnacle.as_ref()),
                club.as_ref(),
            ),
        };
        let entry = with_services(entry, &services, world.kind);
        // A world of a tier, or the Everdark, an adventure world of no tier.
        let columns = (shared.hub_columns && world.kind == WorldKind::Hub)
            || libretrv_world::worlds::TierWorld::of_row(&world).is_some()
            || world.kind.is_club()
            || matches!(
                world.kind,
                WorldKind::Run
                    | WorldKind::TowerLobby
                    | WorldKind::SkyRealm
                    | WorldKind::Minigame
                    | WorldKind::GeodeHub
                    | WorldKind::Tutorial
                    | WorldKind::Delve
                    | WorldKind::GeodeCave
            );
        // The world identity table's (`host::identity`): a delve's its enter key (OBSERVED
        // `geode_delve`), whatever entry it holds before `crate::world::host::delves::install`
        // gives it its own, a cave's its cave's (OBSERVED `geode_cave_a|b|c`); else its entry's.
        let portal_key = host::world_identity(&world, None).place.unwrap_or_else(|| {
            entry
                .descriptor()
                .and_then(|descriptor| crate::reading::parse_world_data(&descriptor.to_raw()))
                .map(|definition| definition.scenario_name)
                .unwrap_or_default()
        });
        let instance = Arc::new(Instance {
            world,
            slot,
            port: bound.port,
            addrs: bound.addrs,
            spawn: Mutex::new(spawn),
            clock: Arc::new(actions::WorldClock::new(std::time::Instant::now())),
            entry: Mutex::new(entry),
            columns,
            portal_key,
            club: club.map(|club| club.club),
            services,
            terraformed: Mutex::new(terraformed),
            stop: shared.shutdown.child_token(),
            accepts: Mutex::new(Vec::new()),
            host: thread.host.clone(),
            thread: Mutex::new(Some(thread)),
            fresh: std::sync::atomic::AtomicBool::new(true),
        });
        for listener in bound.listeners {
            let served = Arc::clone(&instance);
            let accept = spawn_accept(
                shared,
                listener,
                "world",
                instance.stop.clone(),
                move |shared, stream, peer, permit| {
                    serve_connection(shared, Arc::clone(&served), stream, peer, permit)
                },
            );
            lock(&instance.accepts).push(accept);
        }
        info!(
            world = %instance.world.id,
            name = %instance.world.name,
            kind = %instance.world.kind,
            port = instance.port,
            "world instance listening"
        );
        self.served.insert(instance.world.id);
        lock(&self.instances).push(Arc::clone(&instance));
        instance
    }

    /// Stops serving `world`: its listeners close, so that its port and its slot are free again.
    /// Returns whether it was served.
    pub(crate) async fn stop(&self, world: WorldId) -> bool {
        let stopped = {
            let mut instances = lock(&self.instances);
            let at = instances
                .iter()
                .position(|instance| instance.world.id == world);
            at.map(|at| instances.remove(at))
        };
        let Some(instance) = stopped else {
            return false;
        };
        self.served.remove(world);
        instance.stop.cancel();
        let accepts = std::mem::take(&mut *lock(&instance.accepts));
        for accept in accepts {
            let _ = accept.await;
        }
        let thread = lock(&instance.thread).take();
        if let Some(thread) = thread {
            thread.shutdown().await;
        }
        info!(world = %world, port = instance.port, "world instance stopped");
        true
    }
}

/// The zone level by which an invasion comes to `tier`'s world, if any may: an adventure world's
/// (`content::Calendar::invader`: an event's from Elite, OBSERVED aw, the service in Elite to U10
/// worlds, none in Novice, Adept or the hub's own; the standard Shadow Giant from Uber 1, WIKI).
pub(crate) fn invaded_level(tier: &libretrv_world::worlds::TierWorld) -> Option<u8> {
    (tier.realm == libretrv_world::worlds::Realm::Adventure).then(|| tier.tier.get())
}

/// The entry of `world`, whose players appear on `spawn`: for an adventure world of a tier or the
/// Sky Realm, the entry made from `shared`'s hub entry ([`content::HubEntry::adventure`]) with its
/// world's definition, the live events in force, and the columns around the spawn, the Sky
/// Realm's with its own respawn service ([`content::HubEntry::with_respawn`]); for the Shadow
/// Tower's worlds the same with the tower's definition, a run's at its floor's zone level with
/// its Pinnacle's pad and zone name (`run`), and for a club's world, shown as `club` says, its
/// club's; for any other world, the hub entry itself.
pub(crate) fn adventure_entry(
    shared: &Shared,
    world: &World,
    spawn: [i32; 3],
    dungeon_map: Option<&[u8]>,
    (level, pinnacle): (
        Option<ZoneLevel>,
        Option<&libretrv_world::tower::PinnacleZone>,
    ),
    club: Option<&crate::clubs::WorldShown>,
) -> Arc<content::HubEntry> {
    let hub = &shared.hub_entry;
    let id = crate::protocol::wire_world_id(world.id.0);
    let column = [spawn[0], spawn[2]];
    let tier = libretrv_world::worlds::TierWorld::of_row(world);
    // What the calendar has on at the world's making: its zones' events and its invasion, the
    // host's too (`WorldHost::terrain`, `WorldHost::invade`).
    let today = shared.calendar.today(crate::tower::now_ms());
    let invasion = tier
        .filter(|_| club.is_none())
        .and_then(|tier| invaded_level(&tier))
        .and_then(|level| shared.calendar.invader(&today, level))
        .and_then(|(name, every)| {
            let content = shared.world_content.get();
            let mob = content.data.named(name)?;
            Some(crate::protocol::invasion_body(&mob.prefab, every))
        });
    // An adventure2 world's invasion and respawn are its file's (adventure2_services).
    let file = tier.and_then(|tier| match tier.realm {
        libretrv_world::worlds::Realm::Adventure2(key) => Some(key.file()),
        _ => None,
    });
    let own = file.map(adventure2_services);
    let (kind, invasion) = match &own {
        Some((Some((kind, body)), _)) => (*kind, Some(body.clone())),
        Some((None, _)) => (crate::protocol::STANDARD_INVASION, None),
        None => (crate::protocol::STANDARD_INVASION, invasion),
    };
    let definition = match (club, tier) {
        (Some(club), _) => crate::protocol::WorldDefinition::club(
            id,
            club.club.0,
            club.mode,
            club.name.clone(),
            &club.template,
            column,
        ),
        (None, Some(tier_world)) => match tier_world.recipe() {
            Ok(recipe) => {
                // An adventure2 world's event lists are the calendar's at its making, kept across
                // restarts (`Recipe::made_during`); the others' layers today's.
                let made = i64::try_from(world.created_at.unix_timestamp_nanos() / 1_000_000);
                let made = shared.calendar.today(made.unwrap_or_default());
                let recipe = (recipe.made_during(&made.live)).with_events(&today.live);
                crate::protocol::WorldDefinition::adventure(id, &tier_world, &recipe, column)
            }
            Err(error) => {
                // The registry validates a world's recipe before it loads it: a bug.
                tracing::error!(world = %world.id, %error, "the world's recipe is unknown; it gets the hub entry");
                return Arc::clone(hub);
            }
        },
        (None, None) => {
            match crate::protocol::WorldDefinition::tower(id, world.kind, column, level, pinnacle) {
                Some(definition) => definition,
                None => return Arc::clone(hub),
            }
        }
    };
    let descriptor = wire::WorldData {
        world_id: Some(id),
        world: definition.encode().into(),
        ..Default::default()
    };
    let mut entry = hub.adventure_with_dungeons(
        descriptor,
        &columns::adventure_entry(column),
        dungeon_map,
        invasion.as_deref().map(|body| (kind, body)),
    );
    // The prime worlds' Crystal gear service (crate::protocol::crystal_gear_entity).
    let content = shared.world_content.get();
    let crystal = &content.data.loot().gear.crystal;
    let prime = tier.filter(|tier| {
        club.is_none()
            && (tier.realm == libretrv_world::worlds::Realm::Adventure
                || file.is_some_and(|file| file.scenario.crystal_gear))
            && tier.tier.get() >= crystal.service_from
            && !crystal.rows.is_empty()
    });
    if prime.is_some() {
        entry = entry.with_own_service(crate::protocol::CRYSTAL_GEAR_SERVICE, |id| {
            crate::protocol::crystal_gear_entity(id, crystal, &content.items)
        });
    }
    // The Sky Realm's and the tutorial's respawn is `respawn_releasable`, an adventure2 world's
    // its file's (the Everdark's the same, OBSERVED c1101b).
    let respawn = match own {
        Some((_, respawn)) => respawn,
        None => (matches!(world.kind, WorldKind::SkyRealm | WorldKind::Tutorial))
            .then_some(crate::protocol::SKY_RESPAWN.1),
    };
    if let Some(kind) = respawn {
        entry = entry.with_respawn(kind, SKY_RESPAWN_RULE);
    }
    match file {
        Some(file) => Arc::new(adventure2_entry(entry, file)),
        None => Arc::new(entry),
    }
}

/// An adventure2 world's entry from its adventure `entry` (notes/water/plan.md D1b, OBSERVED the
/// Drowned World's, notes/water/travel-entry.md section 10): the portalservice's 0xAC empty
/// (INFERRED for the Everdark), the worldnpctags service its scenario names with its 0x3FE
/// ([`npc_tags_entity`]), and the services in its file's `entry.services` order.
pub(crate) fn adventure2_entry(
    entry: content::HubEntry,
    file: &'static libretrv_world::worlds::Adventure2,
) -> content::HubEntry {
    use crate::protocol::delves::station;
    let mut entry = entry.with_service_component(
        PORTAL_SERVICE,
        station::PORTALS,
        &station::portals_entry(&[]),
    );
    let tags = (file.service_kind(NPC_TAGS_SERVICE)).zip(file.scenario.npc_tags.as_ref());
    if let Some((kind, tags)) = tags {
        entry = entry.with_own_service(NPC_TAGS_SERVICE, |id| npc_tags_entity(id, kind, tags));
    }
    if file.entry.services.is_empty() {
        return entry;
    }
    entry.with_service_order(&file.entry.services)
}

/// The worldnpctags service's entity under `id`: 0x0 {f0 the scenario services' path and `kind`,
/// f2 2}, and 0x3FE {f0 [{f0 the share, f1 the tags}]} (OBSERVED 205 B, notes/water/travel-entry.md
/// section 10; written by hand, 0x3FE is not in the 103-457 schema).
fn npc_tags_entity(
    id: u64,
    kind: &str,
    tags: &libretrv_world::worlds::adventure2::NpcTags,
) -> Vec<u8> {
    use libretrv_content::binfab::{Element, Field, Object, Value, encode_sections};
    let field = |number, value| Field { number, value };
    let path = format!("{SERVICES_PATH}{kind}");
    let own = Object {
        fields: vec![
            field(0, Value::Bytes(path.as_bytes())),
            field(2, Value::Varint(libretrv_codec::wire::zigzag_encode(2))),
        ],
    };
    let names = tags.tags.iter().map(|tag| Value::Bytes(tag.as_bytes()));
    let roll = Object {
        fields: vec![
            field(0, Value::Fixed32(tags.share.to_bits())),
            field(
                1,
                Value::Vector {
                    items: names.collect(),
                    element: Element::Scalar(8),
                    header_extra: 0,
                },
            ),
        ],
    };
    let rolls = Value::Vector {
        items: vec![Value::Object(roll)],
        element: Element::Composite(2),
        header_extra: 0,
    };
    let body = Object {
        fields: vec![field(0, rolls)],
    };
    let mut entity = libretrv_entity::EntityBuilder::new(SERVICE_KIND, id.cast_signed());
    entity.push_raw(0, encode_sections(&[own]));
    entity.push_raw(NPC_TAGS_COMPONENT, encode_sections(&[body]));
    entity.assemble()
}

/// The service that rolls an adventure2 world's mob tags (OBSERVED, its scenario's f6).
const NPC_TAGS_SERVICE: &str = "worldnpctags";

/// Its component (OBSERVED).
const NPC_TAGS_COMPONENT: u64 = 0x3FE;

/// The portal service, whose 0xAC an adventure2 world sends empty (OBSERVED).
const PORTAL_SERVICE: &str = "portalservice";

/// Where a scenario's service paths lie (OBSERVED).
const SERVICES_PATH: &str = "/kiwi/bin/server_data/scenario/services/";

/// A world service's entity kind (OBSERVED, as the Crystal gear service's).
const SERVICE_KIND: u8 = 0x36;

/// What an adventure2 world's entry changes of the hub's services (data/adventure2;
/// notes/water/plan.md D1a): the invasion it keeps, its Colosseum's (`invasion_shadow`, its golem
/// called every `every_ms`, ours: no capture decoded its 0x18A; libretrv_world::invasions), none
/// without a Colosseum; and its respawn's kind, its scenario's `respawn_controller`'s.
fn adventure2_services(
    file: &'static libretrv_world::worlds::Adventure2,
) -> (Option<(&'static str, Vec<u8>)>, Option<&'static str>) {
    let invasion = file.colosseum.as_ref().map(|colosseum| {
        let every = std::time::Duration::from_millis(colosseum.every_ms).as_secs_f64();
        let body = crate::protocol::invasion_body(&colosseum.golem, every);
        (crate::protocol::SHADOW_INVASION, body)
    });
    (invasion, file.service_kind(RESPAWN_CONTROLLER))
}

/// The 0x2F0 f1 f3 of an adventure2 world's entry (OBSERVED 1.0, [`Instance::adventure2_touch`]).
const RECENT_LEVEL: f32 = 1.0;

/// An adventure2 file's `info_f6` that sends its level ([`Instance::info_level`]).
const INFO_F6_LEVEL: &str = "level";

/// The respawn service's name in a scenario's f6 (OBSERVED).
const RESPAWN_CONTROLLER: &str = "respawn_controller";

/// The entry of the coin game's or PvP match's world `world` on the map `map`, whose players
/// appear on `spawn`: the hub entry with the game's definition
/// ([`crate::protocol::WorldDefinition::minigame`], [`crate::protocol::WorldDefinition::pvp`]),
/// the columns around the spawn, its teams and its respawn rule (`crate::protocol::minigames`);
/// the game's own services come with its hosted world.
pub(crate) fn minigame_entry(
    hub: &Arc<content::HubEntry>,
    world: &World,
    spawn: [i32; 3],
    map: &host::GameMap,
) -> Arc<content::HubEntry> {
    use crate::protocol::minigames::{RESPAWN_COMPONENT, RESPAWN_KIND, TEAMS_COMPONENT};
    let id = crate::protocol::wire_world_id(world.id.0);
    let column = [spawn[0], spawn[2]];
    let seed = u32::try_from(world.id.0).unwrap_or_default();
    let definition = match &map.pvp {
        Some([scenario, display]) => {
            crate::protocol::WorldDefinition::pvp(id, seed, &map.path, column, [scenario, display])
        }
        None => crate::protocol::WorldDefinition::minigame(id, seed, &map.path, column),
    };
    let descriptor = wire::WorldData {
        world_id: Some(id),
        world: definition.encode().into(),
        ..Default::default()
    };
    let mut entry =
        hub.adventure_with_dungeons(descriptor, &columns::adventure_entry(column), None, None);
    // An entry without the service gets the game's own (`WorldHost::serve_minigame`).
    if hub.service_holding(TEAMS_COMPONENT).is_some() {
        match crate::protocol::minigames::teams_body(&map.teams) {
            Ok(teams) => entry = entry.with_service_body(TEAMS_COMPONENT, &teams),
            Err(error) => tracing::error!(%error, "a coin game's team could not be built"),
        }
    }
    let respawn_s = content::MinigamesData::builtin().respawn_s;
    match crate::protocol::minigames::respawn_body(respawn_s) {
        Ok(rule) => entry = entry.with_respawn_rule(RESPAWN_KIND, RESPAWN_COMPONENT, &rule),
        Err(error) => tracing::error!(%error, "a coin game's respawn rule could not be built"),
    }
    Arc::new(entry)
}

/// The Sky Realm's respawn rule, 0x18E f0 (OBSERVED 0; the hub's is 2, its meaning UNKNOWN).
const SKY_RESPAWN_RULE: i64 = 0;

/// Reads the first message of a world-port connection and hands the connection to the game or
/// map-data handler.
async fn serve_connection(
    shared: Arc<Shared>,
    instance: Arc<Instance>,
    stream: TcpStream,
    peer: SocketAddr,
    permit: ConnPermit,
) {
    let conn_id = shared.next_conn_id();
    let span = info_span!(
        "world",
        world = %instance.world.name,
        conn = conn_id,
        peer = %peer_ip(&peer)
    );
    async {
        let tally = shared.telemetry.conn_tally(crate::telemetry::Role::World);
        let mut conn = Conn::new(stream, &shared.conn, crate::traffic::Role::World, tally);
        let deadline = Instant::now() + shared.timeouts.login;
        let first = tokio::select! {
            () = shared.shutdown.cancelled() => return,
            first = tokio::time::timeout_at(deadline, conn.recv()) => first,
        };
        // The key exchange first, when the client runs it (crate::kx).
        let first = match first {
            Ok(Ok(message)) => {
                let exchange = crate::kx::exchange(&shared, &mut conn, peer_ip(&peer), message);
                match tokio::time::timeout_at(deadline, exchange).await {
                    Ok(Ok(message)) => Ok(Ok(message)),
                    Ok(Err(refusal)) => {
                        info!("connection refused: {}", refusal.describe());
                        return;
                    }
                    Err(elapsed) => Err(elapsed),
                }
            }
            other => other,
        };
        match first {
            Err(_) => info!("no message within timeouts.login; closing"),
            Ok(Err(error)) => log_end(&error),
            Ok(Ok(message)) => match message.type_id {
                wire::WorldHandshake::TYPE_ID => {
                    conn.deflate_sends();
                    game::serve(&shared, &instance, conn, message, deadline, conn_id).await;
                }
                wire::WorldPostLoginAck::TYPE_ID => {
                    conn.carries_map_data();
                    mapdata::serve(&shared, &instance, conn, message).await;
                }
                other => {
                    conn.outcome(other, crate::telemetry::Outcome::Unhandled);
                    info!(
                        message = %type_name(other),
                        "unexpected first message on a world port; closing"
                    );
                }
            },
        }
    }
    .instrument(span)
    .await;
    drop(permit);
}

/// Logs how a connection ended: quietly for an ordinary close, louder for faults.
pub(crate) fn log_end(error: &ConnError) {
    if error.is_close() {
        debug!("the client closed the connection");
    } else {
        info!(%error, "closing the connection");
    }
}

#[cfg(test)]
mod adventure2_tests {
    use libretrv_entity::{ObjectView, Val};
    use libretrv_world::adventure::AdventureGround;
    use libretrv_world::worlds::{Adventure2, Biome, TierWorld, WorldKey, ZoneLevel};
    use libretrv_world::zones::Hex;

    use crate::protocol::{WORLD_DEFINITION_CLASS, WorldDefinition, wire_world_id};

    /// The captured Everdark's seed (OBSERVED, c1101b conn 8 world f4).
    const SEED: u32 = 1_543_350_857;

    /// FNV-1a 64 of `bytes`.
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
    }

    /// The Everdark as before its move into the adventure2 loader (notes/water/plan.md D1a test
    /// 1): for the captured seed, its `WORLD_DATA` bytes and the services its entry changes, each
    /// pinned from main 71069cb8, and its ground's profile, re-baselined for its corner zone test
    /// (notes/gems/build.md C2) and its file's `atlas_node` (D1b), its shapes' version its text's.
    #[test]
    fn the_everdark_serves_as_before_its_move() {
        let everdark = WorldKey::everdark();
        let world = TierWorld::adventure2(everdark, ZoneLevel::new(12).unwrap(), SEED);
        let recipe = world.recipe().unwrap();
        let definition = WorldDefinition::adventure(wire_world_id(9), &world, &recipe, [-1216, 64]);
        let bytes = definition.encode();
        assert_eq!((bytes.len(), fnv(&bytes)), (1991, 0xfae3_0d2f_df15_928d));
        let (invasion, respawn) = super::adventure2_services(everdark.file());
        let (kind, body) = invasion.unwrap();
        let services = (kind, body.len(), fnv(&body), respawn);
        let pinned = (
            "invasion_shadow",
            49,
            0xeb82_8df2_b672_1eea,
            Some("respawn_releasable"),
        );
        assert_eq!(services, pinned);
        let ground = AdventureGround::new(world, libretrv_world::ShellTemplate::blank()).unwrap();
        assert_eq!(
            ground.profile(),
            "adventure/25 tier=12 seed=1543350857 recipe=1 decor=cbf29ce484222325 \
             shapes=ab37e32cf5b36165 realm=everdark zone_test=corner harvest=5c7436f7d419e4f3"
        );
    }

    /// The Drowned World's worldnpctags entity as the capture holds it: 205 B under id 40 (OBSERVED,
    /// notes/water/travel-entry.md section 10).
    #[test]
    fn the_drowned_worlds_npc_tags_service_is_the_captures_size() {
        let file = WorldKey::of("drowned").unwrap().file();
        let kind = file.service_kind(super::NPC_TAGS_SERVICE).unwrap();
        let tags = file.scenario.npc_tags.as_ref().unwrap();
        assert_eq!(kind, "worldnpctags_boss_random");
        assert_eq!(super::npc_tags_entity(40, kind, tags).len(), 205);
    }

    /// A made-up adventure2 file (libretrv-world's tests/fixtures/adventure2.yaml;
    /// notes/water/plan.md D1a test 2) with a scattered zone of two hexes, zone loot, world f28
    /// and no Colosseum: it loads and validates, its `WORLD_DATA` carries the zone's f19 2 and its
    /// loot, world f15 at hex (0, 0)'s square and f28, and its entry keeps no invasion.
    #[test]
    fn a_made_up_file_writes_its_own_fields() {
        let text = include_str!("../../../libretrv-world/tests/fixtures/adventure2.yaml");
        let file = Adventure2::parse("synthetic", text, &Biome::EVERDARK).unwrap();
        let key = WorldKey::of_file(Box::leak(Box::new(file)));
        let world = TierWorld::adventure2(key, ZoneLevel::new(12).unwrap(), SEED);
        let recipe = world.recipe().unwrap();
        recipe.validate().unwrap();
        assert!(recipe.lists_npc_tags() && !recipe.lists_invasion());
        let definition = WorldDefinition::adventure(wire_world_id(9), &world, &recipe, [0, 0]);
        let site = world.layout().unwrap().site(Hex::ORIGIN);
        let square = |v: f32| (v / 128.0).floor() as i32 * 128 + 64;
        assert_eq!(definition.spawn, [square(site[0]), -1, square(site[1])]);
        let bytes = definition.encode();
        let world_object = (ObjectView::parse(WORLD_DEFINITION_CLASS, &bytes).unwrap())
            .to_obj()
            .unwrap();
        let object = |val: Option<&Val>| match val {
            Some(Val::Obj(object)) => object.clone(),
            other => panic!("{other:?}"),
        };
        let f28 = object(world_object.get(0, 28));
        assert_eq!(f28.get(0, 0), Some(&Val::F32(1501.0)));
        assert_eq!(f28.get(0, 7), Some(&Val::I64(77)));
        let scenario = object(world_object.get(0, 8));
        let Some(Val::List(zones)) = scenario.get(0, 2) else {
            panic!("no zones");
        };
        let scattered = object(zones.get(3));
        assert_eq!(scattered.get(0, 19), Some(&Val::Int(2)));
        let loot = Val::List(vec![Val::Str("LootTable_Biome_Highlands".to_owned())]);
        assert_eq!(scattered.get(0, 10), Some(&loot));
        assert_eq!(
            super::adventure2_services(key.file()),
            (None, Some("respawn_releasable"))
        );
    }
}
