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
}

impl Instance {
    /// The world's id on the wire: in `NM_WORLD_INFO`, its chat channels and the client's
    /// `WORLD_CHANNEL_JOIN` ([`crate::protocol::wire_world_id`]).
    pub(crate) fn wire_world_id(&self) -> i64 {
        crate::protocol::wire_world_id(self.world.id.0)
    }

    /// The entry context of a player with `entity` from `session`.
    pub(crate) fn entry(&self, session: &Session, entity: u64) -> EntryContext {
        EntryContext::new(
            self.world.id.0,
            self.world.name.clone(),
            self.world.kind,
            session.account.id.0,
            session.glyph(),
            entity,
            self.spawn(),
        )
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
        let portal_key = match world.kind {
            WorldKind::GeodeHub => crate::protocol::GEODE_PORTAL_KEY.to_owned(),
            // A delve's transfer names its enter key (OBSERVED `geode_delve`), whatever entry it
            // holds before `crate::world::host::delves::install` gives it its own.
            WorldKind::Delve => crate::world::host::delves::data().world.enter_key.clone(),
            // A cave's transfer names its cave (OBSERVED `geode_cave_a|b|c`).
            WorldKind::GeodeCave => libretrv_world::geode::Cave::letter_of(&world.name)
                .and_then(|letter| host::geode::entry::data().cave(letter))
                .map(|row| row.key.clone())
                .unwrap_or_default(),
            _ => entry
                .descriptor()
                .and_then(|descriptor| crate::reading::parse_world_data(&descriptor.to_raw()))
                .map(|definition| definition.scenario_name)
                .unwrap_or_default(),
        };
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
    // The Everdark's service is its Colosseum's (libretrv_world::invasions): its golem, called
    // every `every_ms` (ours: no capture decoded its 0x18A).
    let everdark = tier.is_some_and(|tier| tier.realm == libretrv_world::worlds::Realm::Everdark);
    let (kind, invasion) = if everdark {
        let colosseum = &libretrv_world::worlds::Everdark::builtin().colosseum;
        let every = std::time::Duration::from_millis(colosseum.every_ms).as_secs_f64();
        let body = crate::protocol::invasion_body(&colosseum.golem, every);
        (crate::protocol::SHADOW_INVASION, Some(body))
    } else {
        (crate::protocol::STANDARD_INVASION, invasion)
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
                let recipe = recipe.with_events(&today.live);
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
            && tier.realm == libretrv_world::worlds::Realm::Adventure
            && tier.tier.get() >= crystal.service_from
            && !crystal.rows.is_empty()
    });
    if prime.is_some() {
        entry = entry.with_own_service(crate::protocol::CRYSTAL_GEAR_SERVICE, |id| {
            crate::protocol::crystal_gear_entity(id, crystal, &content.items)
        });
    }
    // The Everdark's respawn is the Sky Realm's `respawn_releasable` too (OBSERVED, c1101b).
    if everdark || matches!(world.kind, WorldKind::SkyRealm | WorldKind::Tutorial) {
        let (_, kind) = crate::protocol::SKY_RESPAWN;
        return Arc::new(entry.with_respawn(kind, SKY_RESPAWN_RULE));
    }
    Arc::new(entry)
}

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
