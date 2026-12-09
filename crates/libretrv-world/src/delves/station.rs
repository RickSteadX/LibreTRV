//! The ready station, the next-tier portal, the tier start, the depth cap and the laggards (D4;
//! plan D4, gap-2-4 §3-4, floors-boss-chest §6, gap-1-10 §2). data/delves/station.yaml holds
//! its numbers.
//!
//! - **Station** (0x3BE): the boss death stands it (`stand`) with s1 f7 the next depth and s2 f1
//!   the players in the world. It ticks on its own phase from then: its first tick makes it ready
//!   (f9 1, s2 f2 the next tier's point) once the next tier's record is in (ours); a use makes it
//!   summon (f0 the user, f9 2, s2 f0 the time); each tick while it summons adds the members' rate
//!   times the time since the last ([`rate`], [`summon`]), a pulse at most, and the tick that starts
//!   with every pulse done completes it.
//! - **Tier start** (the done tick's frame): the portal on the station's spot, every flask
//!   refilled, the blob, then the updates in the data's order: the 0x3AC tier start, the tier's own
//!   (its start through `path::start_tier`), the station's f9 3, the portalservice's two new
//!   entries (the destination's key a fresh id). The station leaves a moment later.
//! - **Portal**: a use takes its player to the next tier's start (`TeleportTo`, the player moved,
//!   the column view's pass at once); the portal leaves once no player stands behind it.
//! - **Depth cap** ([`at_cap`]): the station stands at f9 4 and never ticks; lair.yaml's cap set
//!   has no sign and no cannot-advance NPC.
//! - **Zones**: the own 0x37C (the region, the one before) a moment after each region change.
//! - **Laggards** (ours): `TELEPORT_TO_LAIR_PROMPT` to a player behind the furthest player's tier,
//!   once a tier; its answer (0x06DA29F6, [`crate::Registry::delve_ahead`]) takes it there.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::DelveData;
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::events::{CommonPart, DelveEvent, Part};
use super::later::What;
use super::path::{self, PathPart};
use super::plan;
use super::types::{REGION_WIDTH, SpawnRecord, region_of};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::{ColumnTerrain, Position, WorldError};

/// The station's, the portalservice's and the own components on the wire, and the lair prompt,
/// each encoded by trvd's `protocol::delves::station`.
#[derive(Debug, Clone, PartialEq)]
pub enum StationPart {
    /// 0x3BE: the fields given.
    Station(StationView),
    /// portalservice 0xAC f0: `entries` {key: {f0 the point, f1 the key}} added, `count` the
    /// map's size after (OBSERVED 2, then 4; trvd's host names the service).
    Portals {
        /// f0's count after.
        count: u64,
        /// Each key and its point.
        entries: Vec<(u64, [f32; 3])>,
    },
    /// The own 0x37C: f0 the region the player stands in, f1 the one before.
    Zone {
        /// f0.
        now: i64,
        /// f1.
        was: i64,
    },
    /// `TELEPORT_TO_LAIR_PROMPT`, no fields (FACT handler FUN_1404413f0).
    LairPrompt,
}

/// 0x3BE's fields, those given (s0 is empty).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StationView {
    /// s1 f0: the members, whole.
    pub members: Option<Vec<EntityId>>,
    /// s1 f1: the progress.
    pub progress: Option<f32>,
    /// s1 f5: the pulses.
    pub pulses: Option<i64>,
    /// s1 f7: the next depth.
    pub depth: Option<i64>,
    /// s1 f9: the state.
    pub state: Option<i64>,
    /// s2 f0: Unix ms of the use or the tick.
    pub stamp_ms: Option<i64>,
    /// s2 f1: the players in the world.
    pub players: Option<i64>,
    /// s2 f2: the next tier's point.
    pub destination: Option<[i32; 3]>,
}

/// The ready station's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StationState {
    /// s1 f7.
    pub(crate) depth: i64,
    /// s1 f9.
    pub(crate) state: i64,
    /// s1 f0, by the players' entities.
    pub(crate) members: Vec<EntityId>,
    /// s1 f1 as kept: held at the cap until the done tick.
    pub(crate) progress: f64,
    /// s1 f5.
    pub(crate) pulses: i64,
    /// s2 f0.
    pub(crate) stamp_ms: Option<i64>,
    /// When the use or the last tick was: a tick's dt runs from it.
    pub(crate) since: Option<Instant>,
    /// s2 f1.
    pub(crate) players: i64,
    /// s2 f2, once ready.
    pub(crate) destination: Option<[i32; 3]>,
    /// Its ticks so far, for the draws.
    pub(crate) ticks: u64,
}

/// The next-tier portal's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PortalState {
    /// The tier it leads to.
    pub(crate) to: u32,
}

/// The cannot-advance sign's state: none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignState {}

/// What a delve keeps of its stations and players (the `station` field of [`super::Delve`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StationRunState {
    /// The region each player was last in, for its 0x37C.
    pub(crate) zones: BTreeMap<SessionId, u32>,
    /// The furthest tier each player was prompted for.
    pub(crate) prompted: BTreeMap<SessionId, u32>,
    /// portalservice 0xAC f0's entries so far, key and point, for a late joiner's entry.
    pub(crate) portals: Vec<(u64, [f32; 3])>,
}

impl StationRunState {
    /// portalservice 0xAC f0's entries so far: each key and its point.
    #[must_use]
    pub fn portals(&self) -> &[(u64, [f32; 3])] {
        &self.portals
    }
}

/// A delayed step of the station and the portal.
#[derive(Debug, Clone, PartialEq)]
pub enum StationStep {
    /// The station's tick.
    Tick(EntityId),
    /// `session`'s use of the station, answered.
    Use {
        /// The station.
        station: EntityId,
        /// Its user.
        session: SessionId,
    },
    /// The station or a portal gone.
    Leave(EntityId),
    /// `session`'s player taken to tier `to`'s start.
    Teleport {
        /// The player's.
        session: SessionId,
        /// The tier.
        to: u32,
    },
    /// `session`'s own 0x37C.
    Zone {
        /// The player's.
        session: SessionId,
        /// f0.
        now: u32,
        /// f1.
        was: u32,
    },
}

fn data() -> &'static StationData {
    &DelveData::builtin().station
}

/// The x where tier `n`'s region begins.
fn origin(n: u32) -> f32 {
    REGION_WIDTH * n as f32
}

/// The players' sessions, entities and regions, in session order.
fn standing(instance: &Instance) -> Vec<(SessionId, EntityId, u32)> {
    (instance.sim.players.iter())
        .map(|(&session, player)| (session, player.entity, region_of(player.position.x)))
        .collect()
}

/// A delay within `range` ms drawn from the run's seed and `parts`.
fn wait(instance: &Instance, parts: &[u64], range: [u64; 2]) -> Duration {
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    path::delay(path::draw(seed, parts), range)
}

fn later(instance: &mut Instance, at: Instant, step: StationStep) {
    if let Some(delve) = instance.delve.as_mut() {
        delve.later_mut().push(at, What::Station(step));
    }
}

fn unix_ms(instance: &Instance, now: Instant) -> i64 {
    instance
        .delve()
        .map_or(0, |delve| path::unix_ms(delve, now))
}

fn station_mut(instance: &mut Instance, id: EntityId) -> Option<&mut StationState> {
    match &mut instance.sim.ents.device.get_mut(&id)?.state {
        DeviceState::Station(state) => Some(state),
        _ => None,
    }
}

/// The station `id`'s f2, f3 and f8 from its prefab, the data's where the content lacks it.
fn settings(instance: &Instance, id: EntityId) -> (i64, i64, bool) {
    let row = &data().station;
    let prefab = (instance.sim.ents.device.get(&id)).map(|device| device.prefab.as_str());
    let station = prefab
        .and_then(|prefab| instance.content().prefabs.get(prefab))
        .and_then(|prefab| prefab.delve.as_ref()?.station.clone());
    station.map_or((row.pulses, row.far_seconds, false), |station| {
        (station.f2, station.f3, station.f8)
    })
}

/// 0x3BE's update of `view` to those shown the station `id`.
fn update(instance: &Instance, id: EntityId, view: StationView) -> Vec<Outgoing> {
    let parts = vec![Part::Station(StationPart::Station(view))];
    instance.to_all(&WorldEvent::Delve(DelveEvent::DeviceUpdate {
        entity: id,
        parts,
    }))
}

/// Whether tier `n`'s boss death is the depth cap's: `n` at the order's Max Floors (f28 f7; plan
/// D4, gap-2-4 §3.5), or the last region of a delve's ground.
#[must_use]
pub fn at_cap(instance: &Instance, n: u32) -> bool {
    let Some(delve) = instance.delve() else {
        return false;
    };
    if n >= delve.order().cap {
        return true;
    }
    let ground = (instance.column_terrain())
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.beyond().delve());
    ground.is_some() && super::timers::ground_index(instance, n + 1).is_none()
}

// the station

/// The device of `kind` tier `n`'s boss death stands at `spot`, facing `yaw`, at `now` (D3b's ring
/// spawns): the ready station with its spawn's fields, at f9 4 at the depth cap, else ticking from
/// a moment on; the cannot-advance sign bare. Its spawn to those who see its column.
pub(crate) fn stand(
    instance: &mut Instance,
    n: u32,
    spot: [f32; 3],
    kind: DeviceKind,
    yaw: Option<f32>,
    now: Instant,
) -> Vec<Outgoing> {
    let data = data();
    let prefab = match kind {
        DeviceKind::Station => data.prefabs.station.clone(),
        _ => kind.prefab().unwrap_or_default().to_owned(),
    };
    let id = instance.sim.ids.next();
    let mut record = SpawnRecord::bare(Some(kind), prefab.clone(), n, spot);
    record.yaw = yaw;
    let mut device = DelveDevice::new(kind, prefab, n);
    if let Some(yaw) = yaw {
        device = device.facing(yaw);
    }
    if kind == DeviceKind::Station {
        let row = &data.station;
        let capped = at_cap(instance, n);
        let depth = plan::plan_of(instance, n).map_or_else(
            || instance.delve().map_or(0, |delve| delve.order().depth + n),
            |plan| plan.depth,
        );
        let state = StationState {
            depth: i64::from(depth) + 1,
            state: if capped {
                row.states.capped
            } else {
                row.states.building
            },
            players: instance.sim.players.len() as i64,
            ..StationState::default()
        };
        record.parts = spawn_parts(&state);
        device.state = DeviceState::Station(state);
        if !capped {
            let wait = wait(instance, &[u64::from(n), 0x3be0], row.first_tick_ms);
            later(instance, now + wait, StationStep::Tick(id));
        }
    }
    instance.spawn_device(id, device, spot, None);
    instance.show_created(id, record)
}

/// The station's spawn over its prefab (OBSERVED gap-2-4 §3.1): s1 f7 (and f9 when not 0), s2 f1,
/// then 0x02 f22.
fn spawn_parts(state: &StationState) -> Vec<Part> {
    let view = StationView {
        depth: Some(state.depth),
        state: (state.state != 0).then_some(state.state),
        players: Some(state.players),
        ..StationView::default()
    };
    vec![
        Part::Station(StationPart::Station(view)),
        Part::Common(CommonPart::Health(data().station.spawn_health)),
    ]
}

/// The parts the column view's sends of the device `id` carry (`hooks::view_parts`): a station's
/// fields as they stand.
pub fn view_parts(instance: &Instance, id: EntityId) -> Vec<Part> {
    let Some(DeviceState::Station(state)) = (instance.sim.ents.device.get(&id)).map(|d| &d.state)
    else {
        return Vec::new();
    };
    let cap = data().station.progress_cap;
    let done = state.state == data().station.states.done;
    let progress = if done {
        state.progress
    } else {
        state.progress.min(cap)
    };
    let view = StationView {
        members: (!state.members.is_empty()).then(|| state.members.clone()),
        progress: (progress != 0.0).then_some(progress as f32),
        pulses: (state.pulses != 0).then_some(state.pulses),
        depth: Some(state.depth),
        state: (state.state != 0).then_some(state.state),
        stamp_ms: state.stamp_ms,
        players: Some(state.players),
        destination: state.destination,
    };
    vec![
        Part::Station(StationPart::Station(view)),
        Part::Common(CommonPart::Health(data().station.spawn_health)),
    ]
}

/// The summoning rate a second of members `distances` from the station, `None` for one gone:
/// 1/`close` within `radius`, else 1/`far` (gap-2-4 §3.3, ours for groups; FACT the client's r).
#[must_use]
pub fn rate(distances: &[Option<f32>], radius: f32, close: i64, far: i64) -> f64 {
    let per = |seconds: i64| {
        if seconds > 0 {
            1.0 / seconds as f64
        } else {
            0.0
        }
    };
    (distances.iter().flatten())
        .map(|&away| if away < radius { per(close) } else { per(far) })
        .sum()
}

/// One summoning tick of `dt` seconds at `rate` (gap-2-4 §3.1): the progress and the pulses after
/// it, and whether it completed. A tick that starts with all `total` pulses completes, its progress
/// not held; any other holds it at `cap` and pulses towards all of them at the cap, else
/// floor(progress · total), one at most.
#[must_use]
pub fn summon(
    progress: f64,
    pulses: i64,
    total: i64,
    rate: f64,
    dt: f64,
    cap: f64,
) -> (f64, i64, bool) {
    if pulses >= total {
        return (progress + rate * dt, pulses, true);
    }
    let progress = (progress + rate * dt).min(cap);
    let target = if progress >= cap {
        total
    } else {
        (progress * total as f64).floor() as i64
    };
    (progress, pulses + i64::from(pulses < target), false)
}

/// The station `id`'s tick at `now` (module docs).
fn tick(instance: &mut Instance, id: EntityId, now: Instant) -> Vec<Outgoing> {
    let row = &data().station;
    let states = &row.states;
    let Some((n, spot)) = (instance.sim.ents.device.get(&id))
        .zip(instance.sim.ents.place.get(&id))
        .map(|(device, place)| (device.tier, place.at))
    else {
        return Vec::new();
    };
    let (total, far, _) = settings(instance, id);
    let recorded = (instance.delve())
        .is_some_and(|delve| delve.service().state().tiers.len() > n as usize + 1);
    let members = match instance
        .sim
        .ents
        .device
        .get(&id)
        .map(|device| &device.state)
    {
        Some(DeviceState::Station(state)) => state.members.clone(),
        _ => return Vec::new(),
    };
    let distances: Vec<Option<f32>> = (members.iter())
        .map(|member| {
            let mut players = instance.sim.players.values();
            let player = players.find(|player| player.entity == *member)?;
            Some(crate::mobs::distance_3d(player.position.to_array(), spot))
        })
        .collect();
    let rate = rate(&distances, row.close_radius, total, far);
    let unix = unix_ms(instance, now);
    let Some(state) = station_mut(instance, id) else {
        return Vec::new();
    };
    state.ticks += 1;
    let ticks = state.ticks;
    let mut view = StationView::default();
    let mut done = false;
    if state.state == states.building && recorded {
        let next = origin(n + 1) as i32;
        let point = [
            next + row.destination[0],
            row.destination[1],
            row.destination[2],
        ];
        state.state = states.ready;
        state.destination = Some(point);
        view.state = Some(states.ready);
        view.destination = Some(point);
    } else if state.state == states.summoning {
        let dt = (state.since).map_or(0.0, |since| {
            now.saturating_duration_since(since).as_secs_f64()
        });
        let cap = row.progress_cap;
        let (progress, pulses, finished) =
            summon(state.progress, state.pulses, total, rate, dt, cap);
        view.pulses = (pulses != state.pulses).then_some(pulses);
        (state.progress, state.pulses) = (progress, pulses);
        if finished {
            state.state = states.done;
            view.state = Some(states.done);
            done = true;
        }
        view.progress = Some(state.progress as f32);
        state.since = Some(now);
        state.stamp_ms = Some(unix);
        view.stamp_ms = Some(unix);
    }
    let current = state.state;
    if !done && current != states.capped {
        let wait = wait(instance, &[id.0, 0x3be1, ticks], row.tick_ms);
        later(instance, now + wait, StationStep::Tick(id));
    }
    if done {
        return complete(instance, id, n, spot, view, now);
    }
    if view == StationView::default() {
        return Vec::new();
    }
    update(instance, id, view)
}

/// `session`'s use of the station `id` at `now`, answered (gap-2-4 §3.2 CanInteract): a ready
/// station summons with it alone; one summoning takes it too when f8 is false.
fn used(instance: &mut Instance, id: EntityId, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let states = &data().station.states;
    let Some(entity) = instance
        .sim
        .players
        .get(&session)
        .map(|player| player.entity)
    else {
        return Vec::new();
    };
    let (_, _, exclusive) = settings(instance, id);
    let unix = unix_ms(instance, now);
    let Some(state) = station_mut(instance, id) else {
        return Vec::new();
    };
    let mut view = StationView::default();
    if state.state == states.ready {
        state.members = vec![entity];
        state.state = states.summoning;
        state.since = Some(now);
        state.stamp_ms = Some(unix);
        view.state = Some(states.summoning);
        view.stamp_ms = Some(unix);
    } else if state.state == states.summoning && !exclusive && !state.members.contains(&entity) {
        state.members.push(entity);
    } else {
        return Vec::new();
    }
    view.members = Some(state.members.clone());
    update(instance, id, view)
}

/// The station `station` of tier `n` at `spot` is done at `now`, its update `done`: the next
/// tier's start in one frame (module docs; plan D4 "Tier-start frame").
fn complete(
    instance: &mut Instance,
    station: EntityId,
    n: u32,
    spot: [f32; 3],
    done: StationView,
    now: Instant,
) -> Vec<Outgoing> {
    let data = data();
    let next = n + 1;
    // The portal on the station's spot.
    let portal = instance.sim.ids.next();
    let prefab = data.prefabs.portal.clone();
    let mut record = SpawnRecord::bare(Some(DeviceKind::Portal), prefab.clone(), n, spot);
    record.yaw = Some(data.portal.yaw);
    let mut device = DelveDevice::new(DeviceKind::Portal, prefab, n).facing(data.portal.yaw);
    device.state = DeviceState::Portal(PortalState { to: next });
    instance.spawn_device(portal, device, spot, None);
    let mut events = instance.show_created(portal, record);
    // The flasks, before the blob (OBSERVED OnFuelChanged where a pool changes).
    let sessions: Vec<SessionId> = instance.sim.players.keys().copied().collect();
    for session in sessions {
        events.extend(super::mods::refill(instance, session, false, now));
    }
    // The blob of the next tier.
    let level = plan::plan_of(instance, next).map_or(0, |plan| plan.level);
    let x = origin(next) as i32;
    let [bx, by, bz] = data.portal.blob_spawn;
    let clock = (instance.delve()).map_or(0.0, |delve| path::world_s(delve, now))
        + data.portal.blob_clock_s;
    let level = i32::try_from(level).unwrap_or(i32::MAX);
    events.extend(super::Delve::blob(instance, level, [x + bx, by, bz], clock));
    // The updates.
    let own = path::start_tier(instance, next, now);
    let dsvc = super::hooks::flush_service(instance);
    let station_update = update(instance, station, done);
    let destination = instance.sim.ids.next();
    let entries = vec![(portal.0, spot), (destination.0, arrival(next))];
    let count = instance.delve.as_mut().map_or(2, |delve| {
        delve.station.portals.extend(entries.iter().copied());
        delve.station.portals.len() as u64
    });
    let portals = WorldEvent::Delve(DelveEvent::Net {
        entity: portal,
        part: Part::Station(StationPart::Portals { count, entries }),
    });
    let sessions = instance.sim.players.keys().copied();
    let portals: Vec<Outgoing> = Outgoing::each(sessions, &portals).collect();
    let mut parts = BTreeMap::from([
        (FramePart::Dsvc, dsvc),
        (FramePart::Own, own),
        (FramePart::Station, station_update),
        (FramePart::Portalservice, portals),
    ]);
    for part in &data.frame_order {
        events.extend(parts.remove(part).unwrap_or_default());
    }
    events.extend(parts.into_values().flatten());
    let wait = wait(instance, &[u64::from(n), 0x3be2], data.station.leave_ms);
    later(instance, now + wait, StationStep::Leave(station));
    events
}

// the portal

/// Where a teleport to tier `n`'s start lands.
fn arrival(n: u32) -> [f32; 3] {
    let [x, y, z] = data().portal.arrive;
    [origin(n) + x, y, z]
}

/// `session`'s player taken to tier `to`'s start at `now`: `TeleportTo` to its client, the player
/// moved there, its region entered (the 0x37C follows the TeleportTo, OBSERVED) and the column
/// view's pass at once; then every portal no player stands behind leaves a moment later. Nothing
/// for a player already there.
fn teleport(instance: &mut Instance, session: SessionId, to: u32, now: Instant) -> Vec<Outgoing> {
    let portal = &data().portal;
    let at = arrival(to);
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    if region_of(player.position.x) >= to {
        return Vec::new();
    }
    player.position = Position::new(at[0], at[1], at[2]);
    player.velocity = [0.0; 3];
    let entity = player.entity;
    let part = Part::Path(PathPart::TeleportTo {
        at,
        yaw: portal.arrive_yaw,
    });
    let net = WorldEvent::Delve(DelveEvent::Net { entity, part });
    let mut events = vec![Outgoing::new(session, net)];
    events.extend(super::hooks::entered(instance, session, at, now));
    events.extend(instance.view_arrived(session, now));
    let behind = standing(instance).iter().map(|&(.., region)| region).min();
    let passed: Vec<EntityId> = (instance.devices())
        .filter_map(|(id, device)| match &device.state {
            DeviceState::Portal(state) if behind.is_none_or(|behind| state.to <= behind) => {
                Some(id)
            }
            _ => None,
        })
        .collect();
    for id in passed {
        let wait = wait(instance, &[id.0, 0x3be3, u64::from(to)], portal.despawn_ms);
        later(instance, now + wait, StationStep::Leave(id));
    }
    events
}

// zones and laggards

/// `session`'s player came into region `n` at `now` (`hooks::on_region_enter`): its 0x37C a
/// moment later where it came from another, then the laggards' prompts.
pub(crate) fn entered(
    instance: &mut Instance,
    session: SessionId,
    n: u32,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let was = delve.station.zones.insert(session, n);
    if let Some(was) = was.filter(|&was| was != n) {
        let parts = [session.0, 0x37c, u64::from(n)];
        let wait = wait(instance, &parts, data().zone_ms);
        later(
            instance,
            now + wait,
            StationStep::Zone {
                session,
                now: n,
                was,
            },
        );
    }
    prompt(instance)
}

/// The own 0x37C of `session`'s player: (`now`, `was`).
fn zone(instance: &Instance, session: SessionId, now: u32, was: u32) -> Vec<Outgoing> {
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let part = Part::Station(StationPart::Zone {
        now: i64::from(now),
        was: i64::from(was),
    });
    let update = DelveEvent::OwnUpdate {
        player: player.entity,
        parts: vec![part],
    };
    vec![Outgoing::new(session, WorldEvent::Delve(update))]
}

/// `TELEPORT_TO_LAIR_PROMPT` to each player behind the furthest player's tier, once a tier (ours;
/// gap-1-10 §2).
fn prompt(instance: &mut Instance) -> Vec<Outgoing> {
    if !data().lair_prompt {
        return Vec::new();
    }
    let standing = standing(instance);
    let Some(furthest) = standing.iter().map(|&(.., region)| region).max() else {
        return Vec::new();
    };
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for (session, entity, region) in standing {
        if region >= furthest || delve.station.prompted.get(&session) == Some(&furthest) {
            continue;
        }
        delve.station.prompted.insert(session, furthest);
        let part = Part::Station(StationPart::LairPrompt);
        let net = WorldEvent::Delve(DelveEvent::Net { entity, part });
        events.push(Outgoing::new(session, net));
    }
    events
}

/// `session`'s answer to the lair prompt at `now`: its player taken to the furthest player's
/// tier's start, when it stands behind it.
pub(crate) fn ahead(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let furthest = standing(instance).iter().map(|&(.., region)| region).max();
    match furthest {
        Some(furthest) => teleport(instance, session, furthest, now),
        None => Vec::new(),
    }
}

impl crate::Registry {
    /// `session`'s client answered the lair prompt (0x06DA29F6) at `now`: its player taken
    /// ahead (`ahead`). Nothing outside a delve's world.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a session in no world.
    pub fn delve_ahead(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, WorldError> {
        let instance = self.located_mut(session)?;
        if instance.delve.is_none() {
            return Ok(Vec::new());
        }
        Ok(ahead(instance, session, now))
    }
}

// the hooks

/// `session`'s player began an interaction with `id` at `now` (`hooks::on_interact`): a station's
/// answer or a portal's teleport a moment later; `None` when `id` is neither.
pub(crate) fn interact(
    instance: &mut Instance,
    session: SessionId,
    id: EntityId,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let (kind, _) = path::device_of(instance, id)?;
    let (step, range) = match (kind, &instance.sim.ents.device.get(&id)?.state) {
        (DeviceKind::Station, _) => (
            StationStep::Use {
                station: id,
                session,
            },
            data().station.reply_ms,
        ),
        (DeviceKind::Portal, DeviceState::Portal(state)) => (
            StationStep::Teleport {
                session,
                to: state.to,
            },
            data().portal.teleport_ms,
        ),
        _ => return None,
    };
    let wait = wait(instance, &[id.0, 0x3be4, session.0], range);
    later(instance, now + wait, step);
    Some(Vec::new())
}

/// The station's and the portal's delayed `step` at `now`.
pub(crate) fn step(instance: &mut Instance, step: StationStep, now: Instant) -> Vec<Outgoing> {
    match step {
        StationStep::Tick(id) => tick(instance, id, now),
        StationStep::Use { station, session } => used(instance, station, session, now),
        StationStep::Leave(id) => instance.remove_device(id),
        StationStep::Teleport { session, to } => teleport(instance, session, to, now),
        StationStep::Zone { session, now, was } => zone(instance, session, now, was),
    }
}

/// The players in the world changed to `players`: s2 f1 of every station standing, and without
/// `gone` among its members (ours, gap-2-4 §3.3-3.4).
fn recount(instance: &mut Instance, players: i64, gone: Option<EntityId>) -> Vec<Outgoing> {
    let ids: Vec<EntityId> = (instance.devices())
        .filter(|(_, device)| device.kind == DeviceKind::Station)
        .map(|(id, _)| id)
        .collect();
    let mut events = Vec::new();
    for id in ids {
        let Some(state) = station_mut(instance, id) else {
            continue;
        };
        let mut view = StationView::default();
        if let Some(gone) = gone
            && state.members.contains(&gone)
        {
            state.members.retain(|member| *member != gone);
            view.members = Some(state.members.clone());
        }
        if state.players != players {
            state.players = players;
            view.players = Some(players);
        }
        if view != StationView::default() {
            events.extend(update(instance, id, view));
        }
    }
    events
}

/// `session`'s player joined (`hooks::on_join`): its region kept for its 0x37C, and the stations'
/// count.
pub(crate) fn joined(instance: &mut Instance, session: SessionId) -> Vec<Outgoing> {
    let region = (instance.sim.players.get(&session)).map(|player| region_of(player.position.x));
    if let Some((delve, region)) = instance.delve.as_mut().zip(region) {
        delve.station.zones.insert(session, region);
    }
    let players = instance.sim.players.len() as i64;
    recount(instance, players, None)
}

/// `session`'s player leaves, still in the world (`hooks::on_leave`): the stations' count and
/// members without it, and what the delve keeps of it forgotten.
pub(crate) fn left(instance: &mut Instance, session: SessionId) -> Vec<Outgoing> {
    let entity = instance
        .sim
        .players
        .get(&session)
        .map(|player| player.entity);
    if let Some(delve) = instance.delve.as_mut() {
        delve.station.zones.remove(&session);
        delve.station.prompted.remove(&session);
    }
    let players = instance.sim.players.len().saturating_sub(1) as i64;
    recount(instance, players, entity)
}

// the data

/// data/delves/station.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct StationData {
    pub src: String,
    pub prefabs: Prefabs,
    pub station: StationRow,
    pub frame_order: Vec<FramePart>,
    pub portal: PortalRow,
    pub zone_ms: [u64; 2],
    pub lair_prompt: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Prefabs {
    pub station: String,
    pub portal: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct StationRow {
    pub first_tick_ms: [u64; 2],
    pub tick_ms: [u64; 2],
    pub reply_ms: [u64; 2],
    pub leave_ms: [u64; 2],
    pub close_radius: f32,
    pub progress_cap: f64,
    pub pulses: i64,
    pub far_seconds: i64,
    pub spawn_health: f64,
    pub destination: [i32; 3],
    pub states: States,
}

/// 0x3BE f9's values.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct States {
    pub building: i64,
    pub ready: i64,
    pub summoning: i64,
    pub done: i64,
    pub capped: i64,
}

/// A group of the tier start's updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum FramePart {
    Dsvc,
    Own,
    Station,
    Portalservice,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PortalRow {
    pub yaw: f32,
    pub teleport_ms: [u64; 2],
    pub despawn_ms: [u64; 2],
    pub arrive: [f32; 3],
    pub arrive_yaw: f32,
    pub blob_spawn: [i32; 3],
    pub blob_clock_s: f64,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::super::lair::tests::{self as lt, ALICE, BOB, put, told, until};
    use super::*;
    use crate::delves::DelveOrder;
    use crate::delves::ground::{DelveGround, DelveRun, fallback};
    use crate::delves::service::{Requirement, ServiceChange};
    use crate::stats::op;
    use crate::test_rig::{account, class, flat_hub, modifier, palette, registry};
    use crate::{
        BlockCatalog, ClassCatalog, ColumnSet, PlayerSeed, Registry, ShellTemplate, WorldContent,
        WorldFactory, WorldSpec,
    };

    /// 0x3BE's update of `id` that `test` takes.
    fn station_told(event: &WorldEvent, id: EntityId, test: impl Fn(&StationView) -> bool) -> bool {
        matches!(event, WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, parts })
            if *entity == id && parts.iter().any(|part| matches!(part,
                Part::Station(StationPart::Station(view)) if test(view))))
    }

    /// The spawn of the device of `kind` among `events`: its entity and record.
    fn spawn_of(events: &[Outgoing], kind: DeviceKind) -> Option<(EntityId, SpawnRecord)> {
        events.iter().find_map(|out| match &out.event {
            WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. })
                if record.kind == Some(kind) =>
            {
                Some((*entity, record.clone()))
            }
            _ => None,
        })
    }

    fn gone(events: &[Outgoing], id: EntityId) -> bool {
        (events.iter())
            .any(|out| matches!(out.event, WorldEvent::PropRemoved { entity, .. } if entity == id))
    }

    fn position(told: &[&WorldEvent], test: impl Fn(&WorldEvent) -> bool) -> usize {
        let found = told.iter().position(|&event| test(event));
        found.unwrap_or_else(|| panic!("not told: {told:#?}"))
    }

    /// The station's numbers (plan D4 test 1): the six observed summonings (gap-2-4 §3.1, the use
    /// to the first tick as observed, the later dts as the progress and the use → done time give
    /// them) give their f1/f5 rows and done values; the group rate; at the depth cap the station
    /// stands at f9 4 and never ticks, with the chest, no sign, no cannot-advance NPC, the stopped
    /// requirement and the next record.
    #[test]
    fn the_station_summons_as_observed_and_stands_still_at_the_cap() {
        type Row = (f64, &'static [(f64, i64)], f64, f64);
        let rows: [Row; 6] = [
            (
                1317.0,
                &[(0.2636, 1), (0.5310, 2), (0.7981, 3), (0.99, 4), (0.99, 5)],
                1.257642,
                7.975,
            ),
            (
                1087.0,
                &[(0.2175, 1), (0.4852, 2), (0.7527, 3), (0.99, 4), (0.99, 5)],
                1.257702,
                7.826,
            ),
            (
                111.0,
                &[
                    (0.0223, 0),
                    (0.2903, 1),
                    (0.5587, 2),
                    (0.8262, 3),
                    (0.99, 4),
                    (0.99, 5),
                ],
                1.272346,
                8.189,
            ),
            (
                1086.0,
                &[(0.2173, 1), (0.4855, 2), (0.7534, 3), (0.99, 4), (0.99, 5)],
                1.258917,
                7.836,
            ),
            (
                1018.0,
                &[(0.2038, 1), (0.4708, 2), (0.7384, 3), (0.99, 4), (0.99, 5)],
                1.257581,
                7.688,
            ),
            (
                961.0,
                &[
                    (0.1923, 0),
                    (0.4606, 1),
                    (0.7288, 2),
                    (0.99, 3),
                    (0.99, 4),
                    (0.99, 5),
                ],
                1.257988,
                9.056,
            ),
        ];
        let row = &data().station;
        let one = rate(&[Some(2.0)], row.close_radius, 5, 180);
        assert!((one - 0.2).abs() < 1e-12);
        for (first_ms, ticks, done, total) in rows {
            let finish = (done - row.progress_cap) / one;
            let mut dts = vec![Some(first_ms / 1000.0)];
            let mut last = ticks[0].0;
            for &(f1, _) in &ticks[1..] {
                let uncapped = f1 < row.progress_cap;
                dts.push(uncapped.then(|| (f1 - last) / one));
                last = f1;
            }
            let capped = dts.iter().filter(|dt| dt.is_none()).count() as f64;
            let rest = (total - dts.iter().flatten().sum::<f64>() - finish) / capped;
            let (mut progress, mut pulses) = (0.0, 0);
            for (dt, &(f1, f5)) in dts.iter().zip(ticks) {
                let finished;
                (progress, pulses, finished) = summon(
                    progress,
                    pulses,
                    5,
                    one,
                    dt.unwrap_or(rest),
                    row.progress_cap,
                );
                assert!(!finished);
                assert!(
                    (progress - f1).abs() < 6e-4,
                    "{first_ms}: {progress} for {f1}"
                );
                assert_eq!(pulses, f5, "{first_ms}");
            }
            let (progress, _, finished) =
                summon(progress, pulses, 5, one, finish, row.progress_cap);
            assert!(finished && (progress - done).abs() < 1e-9, "{first_ms}");
        }
        // A group: 1/f2 a member near, 1/f3 one away, nothing for one gone.
        let group = rate(&[Some(1.0), Some(6.0), None], row.close_radius, 5, 180);
        assert!((group - (0.2 + 1.0 / 180.0)).abs() < 1e-12);

        // The depth cap at tier 0.
        let (_store, mut registry, world) = lt::world();
        let mut now = Instant::now();
        lt::instance(&mut registry, world)
            .delve
            .as_mut()
            .unwrap()
            .order
            .cap = 0;
        let lair = lt::to_second(&mut registry, world, 0, &mut now);
        let _ = registry.delve_interaction(ALICE, lair.second.unwrap(), 1, now);
        let _ = until(&mut registry, &mut now, 400, |registry, _| {
            lt::tier(registry, world, 0).boss.is_some()
        });
        let boss = lt::tier(&registry, world, 0).boss.unwrap();
        let mut events = lt::instance(&mut registry, world)
            .sim
            .admin_kill(boss, ALICE, now);
        events.extend(registry.tick(now));
        let (station, record) = spawn_of(&events, DeviceKind::Station).unwrap();
        let view = StationView {
            depth: Some(24),
            state: Some(row.states.capped),
            players: Some(3),
            ..StationView::default()
        };
        assert_eq!(record.parts[0], Part::Station(StationPart::Station(view)));
        assert!(spawn_of(&events, DeviceKind::Chest { heavy: false }).is_some());
        assert!(spawn_of(&events, DeviceKind::CannotAdvanceSign).is_none());
        let npcs: Vec<&str> = (events.iter())
            .filter_map(|out| match &out.event {
                WorldEvent::MobSpawned(view) => Some(view.kind.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            npcs.iter().all(|npc| !npc.contains("cannotadvance")),
            "{npcs:?}"
        );
        let stopped = ServiceChange::Requirement(Requirement::post_boss_stopped());
        assert!(events.iter().any(|out| matches!(&out.event,
            WorldEvent::Delve(DelveEvent::Service(delta)) if delta.changes.contains(&stopped))));
        let _ = until(&mut registry, &mut now, 1_300, |registry, _| {
            registry.delve(world).unwrap().service().state().tiers.len() == 2
        });
        for _ in 0..75 {
            let events = lt::tick(&mut registry, &mut now);
            assert!(
                !events
                    .iter()
                    .any(|out| station_told(&out.event, station, |_| true))
            );
        }
    }

    /// A depth-23 delve's world on its own ground (the fallback rooms, a blank shell), alice and
    /// bob at its spawn, alice's flasks a pool of 99.
    fn real_world() -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let pool = FuelDef {
            max: 99.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let content =
            WorldContent::new(blocks, classes).with_fuels(FuelDefs::from_defs([(3, pool)]));
        let content = Arc::new(content);
        let members: Vec<_> = (1..=2).map(|n| account(&mut store, n)).collect();
        let mut order = DelveOrder::private(&DelveData::builtin().world, 23, members.clone());
        order.forced.clear();
        let shell = ShellTemplate::blank();
        let ground = DelveGround::new(fallback::rooms(), DelveRun::of(&order, 7), &shell);
        let entry = ground.entry_columns().to_vec();
        let set = ColumnSet::delve(Arc::new(ground), entry, shell).unwrap();
        let [x, y, z] = DelveData::builtin().world.world.spawn;
        let at = Position::new(x, y, z);
        let terrain = ColumnTerrain::from_set_at(set, &content.blocks, at).unwrap();
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })?;
            setup.generator = Box::new(terrain.clone());
            setup.initial_protection.clear();
            Ok(setup)
        };
        let mut registry = registry(content, factory);
        let world = (registry.open_delve(&mut store, &order, 7, (0.0, 1_000))).unwrap();
        for (n, member) in members.into_iter().enumerate() {
            let session = SessionId(n as u64 + 1);
            (registry.join(&mut store, world, session, PlayerSeed::new(member))).unwrap();
            put(&mut registry, world, session, [x, y, z]);
        }
        let instance = registry.instance_mut(world).unwrap();
        let alice = instance.sim.players[&ALICE].entity;
        let id = instance.sim.ids.next();
        let flasks = [modifier(16, op::ADD, 20.0, "flasks")];
        instance
            .sim
            .put_mods(id, alice, id, &flasks, false, &mut Vec::new());
        let service = instance.delve.as_mut().unwrap().service_mut();
        service.set_entity(EntityId(41));
        let _ = service.take_deltas();
        (store, registry, world)
    }

    /// The tier start and the portal on a delve's ground (plan D4 test 2): the ready station
    /// summons with both players; its done tick's frame is the portal's spawn, the flask's refill,
    /// the blob, then the 0x3AC tier start, the station's f9 3 and the portalservice's two entries
    /// (the destination's key not the portal's + 1); the station leaves; the portal takes alice to
    /// tier 1, her 0x37C (1, 0) follows, bob is prompted once and taken ahead by his answer, and
    /// the portal leaves once nobody stands behind it.
    #[test]
    fn the_station_starts_the_next_tier_and_its_portal_takes_the_group_there() {
        let (_store, mut registry, world) = real_world();
        let mut now = Instant::now();
        let _ = registry.delve_tier_start(world, 0, now);
        let instance = lt::instance(&mut registry, world);
        let alice = instance.sim.players[&ALICE].entity;
        let bob = instance.sim.players[&BOB].entity;
        let home = instance.spawn().to_array();
        let spot = [home[0] + 1.0, home[1], home[2] + 1.0];
        let stood = stand(instance, 0, spot, DeviceKind::Station, None, now);
        let (station, _) = spawn_of(&stood, DeviceKind::Station).unwrap();
        let _ = super::super::record::append(instance, 0, now);

        // Ready on its first tick once tier 1's record is in.
        let _ = until(&mut registry, &mut now, 1_400, |_, events| {
            events.iter().any(|out| {
                station_told(&out.event, station, |view| {
                    view.state == Some(1) && view.destination == Some([864, 224, 32])
                })
            })
        });
        // Alice's use, answered 74-113 ms on; bob joins it.
        let used = now;
        let _ = registry.delve_interaction(ALICE, station, 1, now);
        let _ = until(&mut registry, &mut now, 200, |_, events| {
            events.iter().any(|out| {
                station_told(&out.event, station, |view| {
                    view.state == Some(2) && view.members == Some(vec![alice])
                })
            })
        });
        assert!(now - used >= Duration::from_millis(74));
        let _ = registry.delve_interaction(BOB, station, 2, now);
        let _ = until(&mut registry, &mut now, 200, |_, events| {
            events.iter().any(|out| {
                station_told(&out.event, station, |view| {
                    view.members == Some(vec![alice, bob])
                })
            })
        });
        let instance = lt::instance(&mut registry, world);
        let _ = instance.sim.set_fuel(alice, 3, 0.0, now);

        // The done tick's frame.
        let events = until(&mut registry, &mut now, 15_000, |_, events| {
            spawn_of(events, DeviceKind::Portal).is_some()
        });
        let (portal, record) = spawn_of(&events, DeviceKind::Portal).unwrap();
        assert_eq!(
            (record.prefab.as_str(), record.yaw),
            ("portal_delvenexttier", Some(90.0))
        );
        let to_alice = told(&events, ALICE);
        let spawned = position(
            &to_alice,
            |event| matches!(event, WorldEvent::Delve(DelveEvent::Spawn { entity, .. }) if *entity == portal),
        );
        let refilled = position(&to_alice, |event| {
            matches!(event, WorldEvent::FuelChanged { entity, kind: 3, new, .. }
                if *entity == alice && *new == 20.0)
        });
        let f14 = registry
            .delve(world)
            .unwrap()
            .service()
            .state()
            .scalars
            .deadline;
        let path_s = DelveData::builtin().world.timers.path_s;
        let blob = position(&to_alice, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Blob { spawn, clock, .. })
                if *spawn == [864, 224, 32] && (clock - (f14 - path_s + 2_f64.powi(-15))).abs() < 1e-9)
        });
        let service = position(&to_alice, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Service(_)))
        });
        let done = position(&to_alice, |event| {
            station_told(event, station, |view| {
                view.state == Some(3) && view.progress.is_some_and(|f1| f1 > 0.99)
            })
        });
        let entries = position(&to_alice, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Net {
                part: Part::Station(StationPart::Portals { count: 2, entries }), ..
            }) if entries[0] == (portal.0, spot)
                && entries[1].0 > portal.0 + 1
                && entries[1].1 == [864.5, 224.0, 32.5])
        });
        let order = [spawned, refilled, blob, service, done, entries];
        assert!(order.is_sorted(), "{order:?} {to_alice:#?}");
        let tiers = &registry.delve(world).unwrap().service().state().tiers;
        assert!(tiers[1].path_start_ms > 0, "tier 1 began");
        // The station leaves 29-39 ms on.
        let _ = until(&mut registry, &mut now, 120, |_, events| {
            gone(events, station)
        });

        // Alice through the portal: TeleportTo 78-117 ms on, her player moved.
        let through = now;
        let _ = registry.delve_interaction(ALICE, portal, 3, now);
        let events = until(&mut registry, &mut now, 200, |_, events| {
            told(events, ALICE).iter().any(|event| {
                matches!(event, WorldEvent::Delve(DelveEvent::Net {
                    part: Part::Path(PathPart::TeleportTo { at, yaw }), ..
                }) if *at == [864.5, 224.0, 32.5] && (*yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6)
            })
        });
        assert!(now - through >= Duration::from_millis(78));
        let stands = |registry: &mut Registry, id| {
            let instance = lt::instance(registry, world);
            instance.sim.ents.device.contains_key(&id)
        };
        assert!(stands(&mut registry, portal), "bob stands behind it");
        assert!(gone(&events, portal), "out of alice's view at once");
        let x = |registry: &mut Registry, session| {
            lt::instance(registry, world).sim.players[&session]
                .position
                .x
        };
        assert_eq!(x(&mut registry, ALICE), 864.5);
        // Bob, behind, is prompted once; her 0x37C (1, 0) 287-1302 ms on.
        let prompted = |events: &[Outgoing]| {
            (told(events, BOB).iter())
                .filter(|event| {
                    matches!(
                        event,
                        WorldEvent::Delve(DelveEvent::Net {
                            part: Part::Station(StationPart::LairPrompt),
                            ..
                        })
                    )
                })
                .count()
        };
        assert_eq!(prompted(&events), 1);
        let zone = |session, entity| {
            move |_: &Registry, events: &[Outgoing]| {
                told(events, session).iter().any(|event| {
                    matches!(event, WorldEvent::Delve(DelveEvent::OwnUpdate { player, parts })
                        if *player == entity
                            && parts == &[Part::Station(StationPart::Zone { now: 1, was: 0 })])
                })
            }
        };
        let _ = until(&mut registry, &mut now, 1_400, zone(ALICE, alice));
        assert!(now - through <= Duration::from_millis(117 + 1_302 + 40));
        let mut events = registry.teleport_finished(ALICE, now).unwrap();
        events.extend(lt::tick(&mut registry, &mut now));
        assert_eq!(prompted(&events), 0);

        // Bob's answer takes him ahead; the portal leaves once nobody stands behind it.
        let events = registry.delve_ahead(BOB, now).unwrap();
        assert!(told(&events, BOB).iter().any(|event| matches!(
            event,
            WorldEvent::Delve(DelveEvent::Net {
                part: Part::Path(PathPart::TeleportTo { .. }),
                ..
            })
        )));
        assert_eq!(x(&mut registry, BOB), 864.5);
        let (asked, zoned) = (now, zone(BOB, bob));
        let mut left = None;
        let mut his = false;
        while left.is_none() || !his {
            let events = lt::tick(&mut registry, &mut now);
            his |= zoned(&registry, &events);
            if left.is_none() && !stands(&mut registry, portal) {
                left = Some(now - asked);
            }
            assert!(
                now - asked <= Duration::from_millis(1_400),
                "{left:?} {his}"
            );
        }
        assert!(left.unwrap() <= Duration::from_millis(410));
    }
}
