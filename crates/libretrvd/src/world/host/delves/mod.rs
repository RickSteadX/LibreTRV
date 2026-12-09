//! The Delves on the world host (plan §1.8): a delve's world made from its order and seated, its
//! entry built ([`entry`]), its ground (D1a, [`setup`]), the own 0x2F0 of the entry
//! ([`touch`]), and the end of an empty one. The `DelveEvent` dispatch (D0b,
//! `WorldHost::delve_frames`) has one arm per event group calling the group's file; [`gateway`]
//! (D7) and [`public`] (D8) are the hub's stepper and sign; [`records`] (D6c) keeps what a run
//! writes to its players' records.

pub(crate) mod gateway;
pub(crate) mod public;
pub(crate) mod records;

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
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, error};

use super::{AdventureGrounds, Delivery, HostedWorld, Via, WorldHost};
use crate::protocol::delves::entry::{self, DelveDefinition};
use crate::protocol::delves::{forms, service, view};
use crate::travel::Destination;
use crate::world::Instance;
use crate::world::content::HubEntry;

/// The delve data (data/delves/world.yaml).
pub(crate) fn data() -> &'static WorldData {
    &DelveData::builtin().world
}

/// The first tier's zone level, WORLD_DATA f14: its depth's (D2's fit,
/// [`libretrv_world::delves::births::level`]).
pub(crate) fn first_level(depth: u32) -> i32 {
    i32::try_from(libretrv_world::delves::births::level(depth)).unwrap_or(i32::MAX)
}

/// A delve's world's setup from its order (the factory's delve line, `WorldHost::empty`): its
/// ground ([`DelveGround`], plan §1.2) of the world's seed, on the archive's rooms or trvd's own,
/// streamed as an adventure world's columns within the order's bounds, its entry the observed 64
/// columns, its players standing on the data's spawn. No protected area: the ground's cells carry
/// their own protection (the shell's bit 30), and the dirt and path are dug (OBSERVED).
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
    // Each tier dressed as its plan's biome, zone and vault say (D1b).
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
    })
}

/// A delve's entry, made from the hub's (entry.md §2-5): its `WORLD_DATA` `definition`, the hub's
/// services less the data's `dropped`, its respawn service the delve's, then delve_service of
/// `order`'s entry state from world age `w0` and Unix ms `started_ms`, then
/// crystal_gear_generator; its map columns the ground's entry columns (OBSERVED, D1a).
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
    // The world's model sends its deltas on the entry's delve_service (D0b).
    let service = made
        .services()
        .find(|service| service.name.as_deref() == Some("delve_service"));
    if let Some(service) = service.map(|service| EntityId(service.id)) {
        (instance.host).post_world(move |_, host| host.delve_service(world, service));
    }
    instance.set_entry(made);
}

/// The own 0x2F0 of `own`'s entry into a delve of `mode` ([`entry::throttle_touch`]): `worlds`
/// the delves entered, on the wire, the newest last; f2 the data's time before `now_ms`.
pub(crate) fn touch(
    own: u64,
    mode: libretrv_world::DelveKind,
    worlds: &[i64],
    now_ms: i64,
) -> RawMessage {
    let data = data();
    let at = now_ms.saturating_sub(entry::touch_before_ms(data, mode));
    entry::throttle_touch(data, own, worlds, crate::protocol::filetime(at))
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
    /// Its first tier's path then begins (`Registry::delve_tier_start`, D3a): its mobs, its
    /// checkpoint and monoliths, its 0x3AC tier start, which its first player gets as deltas after
    /// its entry.
    pub(crate) fn delve_started(&mut self, world: WorldId, w0: f64, started_ms: i64) {
        if let Some(delve) = self.registry.delve_mut(world) {
            delve.set_started(w0, started_ms);
            let events = self.registry.delve_tier_start(world, 0, Instant::now());
            self.route(events, None);
        }
    }

    /// The delve `world`'s delve_service is the entry's entity `service` (D0b): its model's deltas
    /// go on it ([`libretrv_world::delves::service::DelveService::set_entity`]).
    pub(crate) fn delve_service(&mut self, world: WorldId, service: EntityId) {
        if let Some(delve) = self.registry.delve_mut(world) {
            delve.service_mut().set_entity(service);
        }
    }

    /// The frames of the delve item `event` to `to`, in the order the world pushed them (plan
    /// §1.8): each group's from its file of `protocol::delves`.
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
            // D4's tier start fills it (`protocol::delves::station`).
            DelveEvent::Blob { .. } => Vec::new(),
            DelveEvent::Spawn {
                entity,
                record,
                shooter,
            } => one(forms::spawn(*entity, record, *shooter)),
            DelveEvent::DeviceUpdate { entity, parts } => {
                forms::update(*entity, parts).map_or_else(Vec::new, one)
            }
            DelveEvent::OwnUpdate { player, parts } => {
                forms::update(*player, parts).map_or_else(Vec::new, one)
            }
            DelveEvent::Info { key, args } => one(crate::protocol::keyed_world_line(key, args)),
            DelveEvent::Loc { key, f0, args } => one(forms::loc(key, *f0, args)),
            // The controller's entry in the world quest service's 0xC6 f6 (D3b): the host knows the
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

    /// `to`'s player goes to `world`, a delve's, or back to its delve's hub with `None` (the hub
    /// without one): a world change, whose `WORLD_TRANSFER` travel sends.
    fn delve_transfer(&self, to: SessionId, world: Option<WorldId>) {
        let here = self.registry.world_of(to);
        let destination = match world {
            Some(world) if self.registry.delve(world).is_some() => Destination::Delve(world),
            Some(world) => Destination::World(world),
            None => {
                let hub = here.and_then(|here| self.registry.delve(here)?.order().hub);
                hub.map_or(Destination::Hub, Destination::World)
            }
        };
        if !self.take_trip(to, destination) {
            debug!(session = %to, ?destination, "a delve's transfer went nowhere");
        }
    }

    /// `session`'s client finished its teleport: the delve's hooks (D0b).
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
    /// ([`WorldHost::delve_full`], D8).
    ///
    /// # Errors
    ///
    /// The refusal.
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

    /// Closes the delve `world`: it takes nobody more (D3c at its end; tests). Whether it was one.
    #[allow(dead_code, reason = "D3c closes a delve at its end; the tests do now")]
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
