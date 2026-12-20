//! Runs N-Charge: the health component's second float, 0x02 f21, and the Rocket Boots'
//! thrust that spends it.
use std::time::{Duration, Instant};

use crate::energy::{EnergyStats, Pool};
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// data/geode/ncharge.yaml (each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NchargeData {
    /// Where its values come from.
    pub src: String,
    /// The Rocket Boots' thrust.
    pub thrust: ThrustData,
    /// The falls ([`super::falls`]).
    pub fall: super::falls::FallData,
}

/// The thrust's prefab and timings (ncharge.yaml `thrust`).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThrustData {
    /// The jump thruster's prefab, whose 0x35E f5 is the rate.
    pub prefab: String,
    /// The first step after the begin.
    pub start_ms: u64,
    /// The last step after the end.
    pub tail_ms: u64,
    /// A hold from the ground shorter than this costs nothing.
    pub free_ground_hop_ms: u64,
    /// A hold from the air shorter than this costs nothing.
    pub free_air_ms: u64,
}

fn data() -> &'static NchargeData {
    &super::GeodeData::builtin().ncharge
}

/// The stat of N-Charge's maximum.
pub const NCHARGE_STAT: usize = crate::energy::MAX_NCHARGE;

/// A player's thrust, on its explorer state from its begin until its last step.
#[derive(Debug, Clone, PartialEq)]
pub struct Thrust {
    /// When its jump began.
    begun: Instant,
    ground: bool,
    /// When its jump ended.
    ended: Option<Instant>,
    /// The time its steps are counted to, `None` before the first.
    counted: Option<Instant>,
    /// The points owed, below 1 after each tick.
    owed: f32,
}

impl Thrust {
    /// The whole points due at `now` at `rate` a second, and whether the thrust is over.
    fn due(&mut self, rate: f32, data: &ThrustData, now: Instant) -> (u32, bool) {
        let ms = Duration::from_millis;
        let start = self.begun + ms(data.start_ms);
        let free = ms(if self.ground {
            data.free_ground_hop_ms
        } else {
            data.free_air_ms
        });
        if self.ended.is_some_and(|end| end < self.begun + free) {
            return (0, true);
        }
        if now < start.max(self.begun + free) {
            return (0, false);
        }
        let stop = self.ended.map(|end| end + ms(data.tail_ms));
        let to = stop.map_or(now, |stop| now.min(stop));
        let from = self.counted.unwrap_or_else(|| {
            self.owed = 1.0;
            start
        });
        self.owed += rate * to.saturating_duration_since(from).as_secs_f32();
        self.counted = Some(to.max(from));
        let whole = self.owed.floor();
        self.owed -= whole;
        (whole as u32, stop.is_some_and(|stop| now >= stop))
    }
}

/// `session`'s jump began (`began`) or ended at `now`: its thrust's start, or its end. Nothing for
/// a player not exploring, or an end without a begin.
pub fn jumped(instance: &mut Instance, session: SessionId, began: bool, now: Instant) {
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return;
    };
    let Some(explorer) = player.explorer.as_mut() else {
        return;
    };
    if began {
        explorer.thrust = Some(Thrust {
            begun: now,
            ground: explorer.fall.grounded(),
            ended: None,
            counted: None,
            owed: 0.0,
        });
    } else if let Some(thrust) = explorer.thrust.as_mut() {
        thrust.ended.get_or_insert(now);
    }
}

/// [`jumped`] of `session`'s player in its world: trvd's door (`Ask::Jump`). Its steps come at
/// the ticks ([`tick`]), so nothing is told here.
pub fn thrust(
    registry: &mut crate::Registry,
    session: SessionId,
    began: bool,
    now: Instant,
) -> Vec<Outgoing> {
    if let Ok(instance) = registry.located_mut(session) {
        jumped(instance, session, began, now);
    }
    Vec::new()
}

/// N-Charge's clock at `now`: every explorer's N-Charge regenerated (the exe runs both floats in
/// any mode), then each thrust's steps due, a point a set.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let data = data();
    let base = instance
        .content()
        .thruster
        .map_or(0.0, |thruster| thruster.energy_per_second);
    let sessions: Vec<SessionId> = instance.sessions().collect();
    let mut events = Vec::new();
    for session in sessions {
        // The bound boots' upgrades for the tier it stands in; none bound, nothing.
        let rate = base * super::loadout::thrust_factor(instance, session);
        let Some(player) = instance.sim.players.get_mut(&session) else {
            continue;
        };
        let alive = player.death.is_none();
        let stats = EnergyStats::ncharge(&player.stats);
        let Some(explorer) = player.explorer.as_mut() else {
            continue;
        };
        let (steps, over) = (explorer.thrust.as_mut())
            .map_or((0, false), |thrust| thrust.due(rate, &data.thrust, now));
        if over {
            explorer.thrust = None;
        }
        player.energy_as_ticked().regenerate(now, stats, alive);
        player.energy(now);
        for _ in 0..steps {
            events.extend(change(instance, session, -1.0, now));
        }
    }
    events
}

/// `delta` of N-Charge to `session`'s player at `now` (clouds, crystals, tools): `N =
/// clamp(trunc(N) + Δ, -75, stat 42)` after its regeneration to `now`, its `SetNChargeLocal` when
/// the whole number changed. Nothing for a player not exploring.
pub fn nc_change(
    instance: &mut Instance,
    session: SessionId,
    delta: f64,
    now: Instant,
) -> Vec<Outgoing> {
    let explores = (instance.sim.players.get(&session)).is_some_and(|p| p.explorer.is_some());
    if !explores {
        return Vec::new();
    }
    change(instance, session, delta, now)
}

/// [`nc_change`] of `session`'s player in its world: trvd's door.
pub fn change_in(
    registry: &mut crate::Registry,
    session: SessionId,
    delta: f64,
    now: Instant,
) -> Vec<Outgoing> {
    match registry.located_mut(session) {
        Ok(instance) => nc_change(instance, session, delta, now),
        Err(_) => Vec::new(),
    }
}

/// [`nc_change`]'s set, for an explorer or a thrust's step (one that goes on through a death).
fn change(instance: &mut Instance, session: SessionId, delta: f64, now: Instant) -> Vec<Outgoing> {
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    let (entity, alive) = (player.entity, player.death.is_none());
    let stats = EnergyStats::ncharge(&player.stats);
    let energy = player.energy_as_ticked();
    energy.regenerate(now, stats, alive);
    let value = (f64::from(energy.integer()) + delta.trunc()) as i32;
    let set = energy.set(value, stats);
    player.energy(now);
    set.map(|ncharge| {
        Outgoing::new(
            session,
            WorldEvent::NChargeSet {
                player: entity,
                ncharge,
            },
        )
    })
    .into_iter()
    .collect()
}

/// `session`'s current N-Charge, with its fraction as its last regenerate or set left it: its
/// stat 42 before its first use, when it is full; 0 for a player not here.
#[must_use]
pub fn current(instance: &Instance, session: SessionId) -> f64 {
    (instance.sim.players.get(&session)).map_or(0.0, |player| {
        let held = player.energy_held().ncharge();
        f64::from(held.unwrap_or_else(|| player.stats.value(NCHARGE_STAT)))
    })
}

/// Whether `session`'s energy is N-Charge (hotbar mode 3 of an explorer): its energy's sets go
/// out as `SetNChargeLocal`.
#[must_use]
pub fn routed(registry: &crate::Registry, session: SessionId) -> bool {
    let instance = registry
        .world_of(session)
        .and_then(|w| registry.instance(w));
    let player = instance.and_then(|instance| instance.sim.players.get(&session));
    player.is_some_and(|player| player.energy_stats().pool == Pool::NCharge)
}

/// N-Charge after its maximum, stat 42, went from `old` to `new` for `session`'s player at `now`
/// (`int(N / old * new)`, at least 1, for an N above 0): its `SetNChargeLocal`
/// when the whole number changed.
pub fn rescale(
    instance: &mut Instance,
    session: SessionId,
    old: f64,
    new: f64,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    if player.energy_held().ncharge().is_none() {
        return Vec::new();
    }
    let (entity, alive) = (player.entity, player.death.is_none());
    let stats = EnergyStats {
        max: new as f32,
        ..EnergyStats::ncharge(&player.stats)
    };
    let energy = player.energy_as_ticked();
    energy.regenerate(now, stats, alive);
    let set = energy.rescale(old as f32, stats);
    player.energy(now);
    set.map(|ncharge| {
        Outgoing::new(
            session,
            WorldEvent::NChargeSet {
                player: entity,
                ncharge,
            },
        )
    })
    .into_iter()
    .collect()
}

/// The jump thruster's rate from the install: the 0x35E of ncharge.yaml's prefab; `None` when it
/// cannot be read (a thrust then spends nothing).
pub(crate) fn read_thruster(
    install: &libretrv_content::Install,
) -> Option<libretrv_content::tables::Thruster> {
    let bytes = install.read(&data().thrust.prefab).ok()?;
    libretrv_content::tables::thruster(&bytes)
}
