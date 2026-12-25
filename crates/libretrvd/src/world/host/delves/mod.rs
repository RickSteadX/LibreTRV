//! The Delves on the world host: a delve's world made from its order and seated, its entry built
//! ([`entry`]), its ground ([`setup`]), the player's own 0x2F0 of the entry ([`touch`]), and the
//! end of an empty one.

pub(crate) mod gateway;
pub(crate) mod public;
pub(crate) mod records;
pub(crate) mod rules;
pub(crate) mod run;

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::delves::ground::{DelveGround, DelveRun, fallback};
use libretrv_world::delves::plan::{self, Run};
use libretrv_world::delves::{DelveData, DelveOrder, Refusal, WorldData};
use libretrv_world::{
    ColumnSet, ColumnTerrain, InstanceConfig, InstanceSetup, Position, WorldError, WorldSpec,
};

use libretrv_world::delves::events::{DelveEvent, Part};
use libretrv_world::delves::lair::LairPart;
use libretrv_world::delves::station::StationPart;
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, error};

use super::{AdventureGrounds, Delivery, HostedWorld, Via, WorldHost};
use crate::protocol::WorldTime;
use crate::protocol::delves::entry::{self, DelveDefinition};
use crate::protocol::delves::{forms, service, station, view};
use crate::travel::Destination;
use crate::world::Instance;
use crate::world::content::HubEntry;

/// The delve data (data/delves/world.yaml).
pub(crate) fn data() -> &'static WorldData {
    &DelveData::builtin().world
}

/// The first tier's zone level, WORLD_DATA f14: its depth's (the fit of
/// [`libretrv_world::delves::births::level`]).
pub(crate) fn first_level(depth: u32) -> i32 {
    i32::try_from(libretrv_world::delves::births::level(depth)).unwrap_or(i32::MAX)
}

/// A delve's world's setup from its order (the factory's delve line, `WorldHost::empty`). Its
/// ground ([`DelveGround`]) is of the world's seed, on the archive's rooms or trvd's own,
/// streamed as an adventure world's columns within the order's bounds. Its entry is the observed
/// 64 columns, its players standing on the data's spawn.
pub(crate) fn setup(
    spec: &WorldSpec<'_>,
    content: &libretrv_world::WorldContent,
    adventure: &AdventureGrounds,
    config: &InstanceConfig,
) -> Result<InstanceSetup, WorldError> {
    let data = data();
    let order = spec.delve.ok_or_else(|| {
        WorldError::InvalidConfig("a delve's world is made from its order alone".to_owned())
    })?;
    let rooms = adventure
        .delve_rooms
        .clone()
        .unwrap_or_else(fallback::rooms);
    let run = DelveRun::of(order, spec.seed.unwrap_or_default());
    let shell = adventure.template.clone();
    // Each tier's exits marked as its path mod says, from the same plans as the world's.
    let plans = Run::of(order, spec.seed.unwrap_or_default());
    let marks = plan::marks(&DelveData::builtin().plan, plans);
    // Each tier dressed as its plan's biome, zone and vault say.
    let tiers = Run::of(order, spec.seed.unwrap_or_default());
    let tiers = libretrv_world::delves::ground::dress::tiers(&DelveData::builtin().plan, tiers);
    let ground = Arc::new(
        DelveGround::new(rooms, run, &shell)
            .with_marks(marks)
            .with_tiers(tiers),
    );
    let entry = ground.entry_columns().to_vec();
    let set = ColumnSet::delve(ground, entry, shell)?;
    let mut config = config.clone();
    config.bounds = order.bounds(data);
    config.stream = Some(adventure.stream);
    let [x, y, z] = data.world.spawn;
    let terrain = ColumnTerrain::from_set_at(set, &content.blocks, Position::new(x, y, z))?;
    Ok(InstanceSetup {
        initial_protection: Vec::new(),
        config,
        generator: Box::new(adventure.pooled(terrain)),
        initial_objects: Vec::new(),
        geode: None,
    })
}

/// A delve's entry, made from the hub's: its `WORLD_DATA` `definition`, the hub's services
/// less the data's `dropped`, its respawn service the delve's. Then delve_service of
/// `order`'s entry state from world age `w0` and Unix ms `started_ms`, then
/// crystal_gear_generator. Its map columns are the ground's entry columns.
pub(crate) fn entry(
    hub: &HubEntry,
    definition: &DelveDefinition,
    order: &DelveOrder,
    (w0, started_ms): (f64, i64),
) -> HubEntry {
    let data = data();
    let dropped: Vec<&str> = data.services.dropped.iter().map(String::as_str).collect();
    let state = entry::service_body(data, order, w0, started_ms);
    hub.adventure(
        definition.world_data(data),
        &DelveData::builtin().ground.entry_columns,
    )
    .without_services(&dropped)
    .with_service_component(
        "portalservice",
        station::PORTALS,
        &station::portals_entry(&[]),
    )
    .with_respawn_rule(
        entry::respawn_kind(data),
        data.services.respawn.component,
        &entry::respawn_body(data),
    )
    .with_own_service("delve_service", |id| entry::service_entity(data, id, state))
    .with_own_service("crystal_gear_generator", |id| {
        entry::crystal_entity(data, id)
    })
}

/// Gives the served delve `instance` its entry ([`entry`]), its first tier begun now: W0 its
/// clock's age, which the world host's run keeps too.
pub(crate) fn install(
    hub: &HubEntry,
    instance: &Instance,
    order: &DelveOrder,
    seed: u32,
    started_ms: i64,
) {
    let w0 = instance.clock.time_at(Instant::now()).age;
    let world = instance.world.id;
    instance
        .host
        .post_world(move |_, host| host.delve_started(world, w0, started_ms));
    let hub_id = order.hub.map(|hub| crate::protocol::wire_world_id(hub.0));
    let definition = DelveDefinition {
        id: instance.wire_world_id(),
        seed,
        level: first_level(order.depth),
        record: entry::matchmaking(data(), order, hub_id),
    };
    let made = entry(hub, &definition, order, (w0, started_ms));
    // The world's model sends its deltas on the entry's delve_service.
    let service = made
        .services()
        .find(|service| service.name.as_deref() == Some("delve_service"));
    if let Some(service) = service.map(|service| EntityId(service.id)) {
        (instance.host).post_world(move |_, host| host.delve_service(world, service));
    }
    instance.set_entry(made);
}

/// The own 0x2F0 of `own`'s entry into a delve of `mode` ([`entry::throttle_touch`]). `worlds`
/// is the delves entered, on the wire, the newest last. f1 is the account's throttle `throttle`
/// (Unix ms it was set, the level then: the gateway settles it at the rush). Else it is the
/// data's level its time before `now_ms` (an entry with no rush: an admin's `/delve`).
pub(crate) fn touch(
    own: u64,
    mode: libretrv_world::DelveKind,
    worlds: &[i64],
    now_ms: i64,
    throttle: Option<(i64, f32)>,
) -> RawMessage {
    let data = data();
    let (at, level) = throttle.unwrap_or_else(|| {
        let at = now_ms.saturating_sub(entry::touch_before_ms(data, mode));
        (at, data.throttle_touch.level)
    });
    entry::throttle_touch(own, worlds, crate::protocol::filetime(at), level)
}

impl WorldHost {
    /// `account`'s world-creation throttle as its record keeps it: the Unix ms it was last set
    /// and the level then; `None` for one never set (`touch`).
    pub(crate) fn delve_throttle(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> Option<(i64, f32)> {
        let record = libretrv_world::delves::store::DelveRecord::load(store, account).ok()?;
        let throttle = record.throttle;
        (throttle.at_ms > 0).then_some((throttle.at_ms, throttle.level))
    }
}

impl WorldHost {
    /// The world of one delve of `order`, of `seed`, made and loaded
    /// ([`libretrv_world::Registry::open_delve`]), its first tier begun at Unix ms `started_ms`.
    pub(crate) fn serve_delve(
        &mut self,
        store: &mut Store,
        order: &DelveOrder,
        seed: u32,
        started_ms: i64,
    ) -> Result<HostedWorld, WorldError> {
        let seed = i64::from(seed);
        let id = self
            .registry
            .open_delve(store, order, seed, (0.0, started_ms))?;
        self.hosted(store, id)
    }

    /// The delve `world`'s first tier began at world age `w0`, Unix ms `started_ms`.
    pub(crate) fn delve_started(&mut self, world: WorldId, w0: f64, started_ms: i64) {
        if let Some(delve) = self.registry.delve_mut(world) {
            delve.set_started(w0, started_ms);
            let events = self.registry.delve_tier_start(world, 0, Instant::now());
            self.route(events, None);
        }
    }

    /// The delve `world`'s delve_service is the entry's entity `service`: its model's deltas
    /// go on it ([`libretrv_world::delves::service::DelveService::set_entity`]).
    pub(crate) fn delve_service(&mut self, world: WorldId, service: EntityId) {
        if let Some(delve) = self.registry.delve_mut(world) {
            delve.service_mut().set_entity(service);
        }
    }

    /// The frames of the delve item `event` to `to`, in the order the world pushed them: each
    /// group's from its file of `protocol::delves`.
    pub(super) fn delve_frames(
        &self,
        event: &DelveEvent,
        to: SessionId,
    ) -> Vec<(Vec<RawMessage>, Via)> {
        let one = |message: RawMessage| vec![(vec![message], Via::World(Delivery::Reliable))];
        match event {
            DelveEvent::Service(delta) => match service::update(data(), delta) {
                Ok(message) => one(message),
                Err(error) => {
                    // The model's types rule this out; a bug.
                    error!(%error, "a delve service delta could not be built");
                    Vec::new()
                }
            },
            // The world's definition anew, its zone level, respawn point and clock changed (at a
            // path's end and at a tier's start).
            DelveEvent::Blob {
                level,
                spawn,
                clock,
            } => self
                .delve_definition(to)
                .map_or_else(Vec::new, |definition| {
                    one(definition.blob(data(), WorldTime { age: *clock }, *level, *spawn))
                }),
            // A store's catalogs follow its spawn in the frame (the armor forge, `merchants`).
            DelveEvent::Spawn {
                entity,
                record,
                shooter,
            } => {
                let spawn = forms::spawn(*entity, record, *shooter);
                let cell = record.at.map(|v| v.floor() as i32);
                let store = self.placed_store_update(&record.prefab, cell, entity.0);
                let frame = std::iter::once(spawn).chain(store).collect();
                vec![(frame, Via::World(Delivery::Reliable))]
            }
            DelveEvent::DeviceUpdate { entity, parts } => {
                forms::update(*entity, parts).map_or_else(Vec::new, one)
            }
            DelveEvent::OwnUpdate { player, parts } => {
                forms::update(*player, parts).map_or_else(Vec::new, one)
            }
            DelveEvent::Info { key, args } => one(crate::protocol::keyed_world_line(key, args)),
            DelveEvent::Loc { key, f0, args } => one(forms::loc(key, *f0, args)),
            // The controller's entry in the world quest service's 0xC6 f6: the host knows the
            // service.
            DelveEvent::Net {
                entity,
                part: Part::Lair(LairPart::Done { cell, shape, count }),
            } => {
                let Some(service) = self.entry.service_holding(crate::protocol::WORLD_QUESTS)
                else {
                    return Vec::new();
                };
                let done = [(entity.0, *cell, *shape)];
                one(crate::protocol::world_quests_done(service, *count, &done))
            }
            // The portal service's new entries: the host knows the service.
            DelveEvent::Net {
                part: Part::Station(StationPart::Portals { count, entries }),
                ..
            } => {
                let Some(service) = self.entry.service_holding(station::PORTALS) else {
                    return Vec::new();
                };
                one(station::portals(service, *count, entries))
            }
            DelveEvent::Net { entity, part } => {
                forms::net(*entity, part).map_or_else(Vec::new, one)
            }
            DelveEvent::Transfer { to: world } => {
                self.delve_transfer(to, *world);
                Vec::new()
            }
            DelveEvent::Turn { entity, yaw } => one(view::turn(*entity, *yaw)),
        }
    }

    /// The definition of the delve `session`'s player is in, as its entry made it ([`install`]):
    /// its world id, its seed, its first tier's level and its matchmaking record.
    fn delve_definition(&self, session: SessionId) -> Option<DelveDefinition> {
        let world = self.registry.world_of(session)?;
        let delve = self.registry.delve(world)?;
        let order = delve.order();
        let hub = order.hub.map(|hub| crate::protocol::wire_world_id(hub.0));
        Some(DelveDefinition {
            id: crate::protocol::wire_world_id(world.0),
            seed: u32::try_from(delve.seed()).unwrap_or_default(),
            level: first_level(order.depth),
            record: entry::matchmaking(data(), order, hub),
        })
    }

    /// The delve_service's 0x3AC and portalservice's 0xAC in `session`'s entry as the players
    /// already in its world hold them (for late joiners; [`service::body`],
    /// [`station::portals_entry`]): each service's id, wire and body, for the entry's
    /// `service_bodies`; none outside a delve.
    pub(crate) fn delve_entry_bodies(&self, session: SessionId) -> Vec<(u64, u64, Vec<u8>)> {
        let Some(delve) = (self.registry.world_of(session)).and_then(|w| self.registry.delve(w))
        else {
            return Vec::new();
        };
        let mut bodies = Vec::new();
        let model = delve.service();
        if let Some(entity) = model.entity() {
            match service::body(data(), model.told()) {
                Ok(body) => bodies.push((entity.0, data().services.delve_service.component, body)),
                Err(error) => error!(%error, "a delve's entry 0x3AC failed"),
            }
        }
        let portals = delve.station().portals();
        if let Some(id) = (!portals.is_empty())
            .then(|| self.entry.service_holding(station::PORTALS))
            .flatten()
        {
            bodies.push((id, station::PORTALS, station::portals_entry(portals)));
        }
        bodies
    }

    /// `session`'s client answered the lair prompt (0x06DA29F6): its player taken ahead
    /// ([`libretrv_world::Registry::delve_ahead`]).
    pub(crate) fn delve_ahead(&mut self, session: SessionId) {
        if let Ok(events) = self.registry.delve_ahead(session, Instant::now()) {
            self.route(events, None);
        }
    }

    /// `to`'s player goes to `world`, a delve's, or back to the world its delve was entered from
    /// with `None` (the hub without one): a world change, whose `WORLD_TRANSFER` travel sends.
    fn delve_transfer(&self, to: SessionId, world: Option<WorldId>) {
        let here = self.registry.world_of(to);
        let destination = match world {
            Some(world) if self.registry.delve(world).is_some() => Destination::Delve(world),
            Some(world) => Destination::World(world),
            None => {
                let kind = here
                    .and_then(|here| self.registry.instance(here))
                    .map(|i| i.kind());
                let cave = kind.map(crate::world::host::geode::exits::death_target);
                if let Some(crate::world::host::geode::Route::Handled(out)) = cave {
                    out
                } else {
                    let hub = here.and_then(|here| self.registry.delve(here)?.order().hub);
                    hub.map_or(Destination::Hub, Destination::Home)
                }
            }
        };
        if !self.take_trip(to, destination) {
            debug!(session = %to, ?destination, "a delve's transfer went nowhere");
        }
    }

    /// `session`'s client finished its teleport: the delve's hooks.
    pub(crate) fn delve_teleport_finished(&mut self, session: SessionId) {
        if let Ok(events) = self.registry.teleport_finished(session, Instant::now()) {
            self.route(events, None);
        }
    }

    /// `session`'s begin on `subject`, its counter `counter`, when `subject` is a delve device: the
    /// delve's hook answers it ([`libretrv_world::Registry::delve_interaction`]). Whether it was
    /// one.
    pub(super) fn delve_interaction(
        &mut self,
        session: SessionId,
        subject: i64,
        counter: i64,
    ) -> bool {
        let Some(device) = u64::try_from(subject).ok().map(EntityId) else {
            return false;
        };
        let now = Instant::now();
        match self
            .registry
            .delve_interaction(session, device, counter, now)
        {
            Some(events) => {
                self.route(events, None);
                true
            }
            None => false,
        }
    }

    /// Whether `account`'s player may enter `world`: any world but a delve's; a delve's member
    /// while it is open ([`libretrv_world::delves::Delve::admits`]) and not full
    /// ([`WorldHost::delve_full`]).
    pub(crate) fn delve_seat(&self, world: WorldId, account: AccountId) -> Result<(), Refusal> {
        let Some(delve) = self.registry.delve(world) else {
            return Ok(());
        };
        match delve.admits(account) {
            Err(Refusal::Closed) => Err(Refusal::Closed),
            _ if self.delve_full(world, account) => Err(Refusal::Full),
            admitted => admitted,
        }
    }

    /// Where a login of `account` that goes back into `world` starts: at `left`, where its player
    /// stood, but in a delve at its last tier's start ([`libretrv_world::delves::station::way_back`]),
    /// `None` for the world's spawn. The delve gets a fresh linger, for its player counts only
    /// once its client has loaded. Refused by a delve that has no seat for it
    /// ([`WorldHost::delve_seat`]) and by a world that ended.
    pub(crate) fn login_back(
        &mut self,
        world: WorldId,
        account: AccountId,
        left: Option<[f32; 3]>,
    ) -> Result<Option<[f32; 3]>, Refusal> {
        self.registry.instance(world).ok_or(Refusal::Closed)?;
        self.delve_seat(world, account)?;
        let Some(delve) = self.registry.delve(world) else {
            return Ok(left);
        };
        let start = libretrv_world::delves::station::way_back(delve);
        self.registry.keep_run(world);
        Ok(start)
    }

    /// The world descriptor anew for `session`'s player joining its delve's world after a tier
    /// began. It is the blob of the current zone level and respawn point
    /// (`libretrv_world::delves::Delve::descriptor`), which the players present were sent. Its
    /// entry's WORLD_DATA holds the first tier's. `None` while those stand (for a late joiner).
    pub(crate) fn delve_join_blob(&self, session: SessionId) -> Option<RawMessage> {
        let world = self.registry.world_of(session)?;
        let delve = self.registry.delve(world)?;
        let (clock, level, spawn) = delve.descriptor(Instant::now())?;
        let definition = self.delve_definition(session)?;
        Some(definition.blob(data(), WorldTime { age: clock }, level, spawn))
    }

    /// The delve device `subject` names in `session`'s player's world whose use the host's station
    /// code serves (`libretrv_world::delves::devices::DeviceKind::hosted`): its prefab and
    /// the cell it stands in; `None` for anything else.
    pub(super) fn hosted_device(
        &self,
        session: SessionId,
        subject: i64,
    ) -> Option<(String, [i32; 3])> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let (device, at) = instance.delve_device(EntityId(u64::try_from(subject).ok()?))?;
        let cell = at.map(|v| v.floor() as i32);
        device.kind.hosted().then(|| (device.prefab.clone(), cell))
    }

    /// `OnRequestDenied (reason, false)` on `account`'s own entity in this host's world: a delve's
    /// seat refused (`crate::delves::public::seat_refused`).
    pub(crate) fn delve_denied(&mut self, account: AccountId, reason: i64) {
        let Some(session) = self.session_of_account(account) else {
            return;
        };
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let denied = crate::protocol::request_denied(entity, reason, false);
        self.deliver_frame(session, vec![denied], Delivery::Reliable);
    }

    /// Closes the delve `world`: it takes nobody more (tests; the world closes itself at its
    /// shutdown, `libretrv_world::delves::shutdown`). Whether it was one.
    #[allow(
        dead_code,
        reason = "the world closes itself at its shutdown; the tests close early"
    )]
    pub(crate) fn close_delve(&mut self, world: WorldId) -> bool {
        (self.registry.delve_mut(world))
            .map(libretrv_world::delves::Delve::close)
            .is_some()
    }

    /// The delves' worlds whose players have all been gone `linger` at `now`, ended and deleted
    /// ([`libretrv_world::Registry::end_idle_runs`]).
    pub(crate) fn end_idle_delves(
        &mut self,
        store: &mut Store,
        now: Instant,
        linger: Duration,
    ) -> Vec<WorldId> {
        let ended = (self.registry).end_idle_runs(store, now, linger, WorldKind::Delve);
        for world in &ended {
            self.clocks.remove(world);
        }
        ended
    }
}
